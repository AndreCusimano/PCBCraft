//! User preferences: the saved settings file, the config and Documents folders, and the old-name remap.

use super::*;
use crate::ui_kit::table::ColumnSet;

/// Names used before the rename, newest first: settings and components saved under them are still read.

/// User preferences, saved next to the user's other settings.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Prefs {
    pub(super) reopen_last: bool,
    /// Tools > Live DRC: the rule check runs in the background after edits (default on).
    pub(super) online_drc: bool,
    pub(super) projects_on_start: bool,
    /// Board units: millimetres (true) or mils. Old files' `units_mm: false` (which also meant U for schematics)
    /// keep their board unit.
    pub(super) units_mm: bool,
    /// Schematic lengths in inches (false: millimetres). Files saved before this setting read as millimetres,
    /// which is what an old `units_mm: false` (U) becomes.
    pub(super) sheet_inch: bool,
    pub(super) show_status: bool,
    pub(super) show_hints: bool,
    pub(super) show_open_markers: bool,
    pub(super) show_checks: bool,
    pub(super) workspace_dir: String,
    pub(super) default_paper: String,
    pub(super) default_grid: f32,
    pub(super) default_hotspot: bool,
    pub(super) board_w: f32,
    pub(super) board_h: f32,
    pub(super) route_width: f32,
    pub(super) pcb_3d: bool,
    pub(super) script_font: f32,
    pub(super) line_numbers: bool,
    pub(super) recent_groups: Vec<String>,
    /// Projects and project groups opened or saved, newest first (the Open window's table).
    #[serde(default)]
    pub(super) recent_projects: Vec<String>,
    /// Folder of the local component library.
    pub(super) library_dir: String,
    /// The default library: the active one of the Components section (the radio in General), used by the
    /// Components panel, new projects and placement. Unknown names fall back to "PCBCraft", else the first.
    #[serde(default = "default_library_name")]
    pub(super) default_library: String,
    /// Let an AI assistant work with the app through MCP (local connection only).
    pub(super) mcp_enabled: bool,
    pub(super) mcp_port: u16,
    /// Panels kept in the right dock (the rest are on the left).
    pub(super) dock_right: Vec<String>,
    /// Panel layout: (panel name, side 0 = left / 1 = right, group 0 = top / 1 = bottom).
    /// Empty in older files, which only have `dock_right`.
    #[serde(default)]
    pub(super) dock_layout: Vec<(String, u8, u8)>,
    /// Names of the open panels (all sides). None in older files: the first panel of each old group is open.
    #[serde(default)]
    pub(super) dock_open: Option<Vec<String>>,
    /// Height weight of each panel that has been shown (panel name, weight), kept while it is closed.
    /// Empty in older files: the panels then share the heights equally.
    #[serde(default)]
    pub(super) dock_weights: Vec<(String, f32)>,
    /// The panels open last time each side had any (left, right): the rail's menu button brings them back.
    #[serde(default)]
    pub(super) dock_last_open: Vec<Vec<String>>,
    /// Version of the panel order in `dock_layout`; 0 in files saved before this layout version, whose panels are put in
    /// the current default order once on load (`migrate_dock_layout`), keeping which are open and their heights.
    #[serde(default)]
    pub(super) dock_layout_version: u32,
    /// Shortcut keys changed by the person (command id -> key text, "" = none).
    pub(super) keys: std::collections::BTreeMap<String, String>,
    /// Autosave a backup copy every `autosave_minutes` while a document is modified.
    #[serde(default = "default_true")]
    pub(super) autosave: bool,
    #[serde(default = "default_autosave_minutes")]
    pub(super) autosave_minutes: u32,
    /// Backup copies kept per project group (older ones are deleted).
    #[serde(default = "default_backup_copies")]
    pub(super) backup_copies: u32,
    /// Backup folder; "" = a History folder next to the project group file (the config folder when unsaved).
    #[serde(default)]
    pub(super) backup_dir: String,
    /// Tools > Annotate also renames the linked board footprints (back-annotation).
    #[serde(default = "default_true")]
    pub(super) back_annotate: bool,
    /// Keep the schematic and the board in sync (parts added or removed on one side appear on the other).
    #[serde(default = "default_true")]
    pub(super) live_sync: bool,
    /// User variables for 3D model paths (`${NAME}` in a footprint's model path).
    #[serde(default)]
    pub(super) model_vars: std::collections::BTreeMap<String, String>,
    /// KiCad folder (with symbols, footprints, 3dmodels) for the KiCad library source; "" = the installed KiCad.
    #[serde(default)]
    pub(super) kicad_dir: String,
    /// Tools > Cross Select Mode: selecting components in the schematic or the board selects them in the other.
    #[serde(default = "default_true")]
    pub(super) cross_select: bool,
    /// Sheet template and stack-up a new project takes (names in the general library).
    #[serde(default = "default_template_name")]
    pub(super) default_template: String,
    #[serde(default = "default_stackup_name")]
    pub(super) default_stackup: String,
    /// Rules and output job a new project takes (names in the general library). Variants are not a
    /// default: each project has its own. (Prefs files saved with a `default_variants` field still read:
    /// unknown fields are ignored.)
    #[serde(default = "default_rules_name")]
    pub(super) default_rules: String,
    #[serde(default = "default_outjob_name")]
    pub(super) default_outjob: String,
    /// Column arrangement of every table whose columns the person can choose, keyed by the table id: the
    /// order, the hidden columns and the dragged widths (see `table::ColumnSet`).
    #[serde(default)]
    pub(super) table_columns: std::collections::HashMap<String, ColumnSet>,
    /// Dragged column widths of the plain tables (no column chooser), keyed by the table id; 0 = not dragged.
    #[serde(default)]
    pub(super) table_widths: std::collections::HashMap<String, Vec<f32>>,
    /// Open state of the Properties sections by key ("Via › Via Stack"); true = open. Absent = open.
    #[serde(default)]
    pub(super) section_open: std::collections::HashMap<String, bool>,
    /// The Components table's columns as saved before `table_columns` existed: moved over on load, not written.
    #[serde(default, skip_serializing)]
    lib_columns: Option<ColumnSet>,
    /// Selection filter of the board (the chips of the Board Properties, in `props_board::FILTERS` order):
    /// the kinds that can be selected. Every document of the kind shares it.
    #[serde(default = "all_on_board")]
    pub(super) sel_filter_pcb: [bool; 13],
    /// Selection filter of the schematic (`panels::FILTERS` order); shared like the board's.
    #[serde(default = "all_on_sheet")]
    pub(super) sel_filter_sheet: [bool; 12],
    /// View Configuration > Object Visibility of the board (`pcb::obj_kind::BoardKind` order, the selection
    /// filter's kinds): the kinds drawn and pickable. Every board shares it; missing = all visible.
    #[serde(default = "all_on_board")]
    pub(super) obj_vis_pcb: [bool; 13],
    /// Object Visibility of the schematic (`sheet::obj_kind::SheetKind` order); shared like the board's.
    #[serde(default = "all_on_sheet")]
    pub(super) obj_vis_sheet: [bool; 12],
    /// Project Options opens the classic window (the old tabs) instead of the new one.
    pub(super) classic_project_options: bool,
    /// Preferences opens the classic window (the old tree) instead of the new one.
    pub(super) classic_preferences: bool,
}

fn all_on_board() -> [bool; 13] {
    [true; 13]
}

fn all_on_sheet() -> [bool; 12] {
    [true; 12]
}

fn default_template_name() -> String {
    "Standard A4".into()
}

fn default_library_name() -> String {
    crate::library_set::DEFAULT_LIBRARY.into()
}

fn default_rules_name() -> String {
    "Default".into()
}

fn default_outjob_name() -> String {
    "Fabrication".into()
}

fn default_stackup_name() -> String {
    "2 layers 1.6 mm".into()
}

fn default_true() -> bool {
    true
}

fn default_autosave_minutes() -> u32 {
    5
}

fn default_backup_copies() -> u32 {
    5
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            reopen_last: false,
            online_drc: true,
            projects_on_start: true,
            units_mm: true,
            sheet_inch: false,
            sel_filter_pcb: all_on_board(),
            sel_filter_sheet: all_on_sheet(),
            obj_vis_pcb: all_on_board(),
            obj_vis_sheet: all_on_sheet(),
            classic_project_options: false,
            classic_preferences: false,
            show_status: true,
            show_hints: true,
            show_open_markers: true,
            show_checks: true,
            workspace_dir: default_dir().display().to_string(),
            default_paper: "A4".into(),
            default_grid: 10.0,
            default_hotspot: true,
            board_w: 80.0,
            board_h: 60.0,
            route_width: 0.3,
            pcb_3d: false,
            script_font: 13.0,
            line_numbers: true,
            recent_groups: vec![],
            recent_projects: vec![],
            library_dir: default_dir().join("Library").display().to_string(),
            default_library: default_library_name(),
            mcp_enabled: true,
            mcp_port: mcp::DEFAULT_PORT,
            keys: Default::default(),
            autosave: true,
            autosave_minutes: default_autosave_minutes(),
            backup_copies: default_backup_copies(),
            backup_dir: String::new(),
            kicad_dir: String::new(),
            cross_select: true,
            default_template: default_template_name(),
            default_stackup: default_stackup_name(),
            default_rules: default_rules_name(),
            default_outjob: default_outjob_name(),
            back_annotate: true,
            live_sync: true,
            model_vars: Default::default(),
            dock_layout: default_dock_layout(),
            dock_open: Some(DEFAULT_OPEN.iter().map(|s| s.to_string()).collect()),
            dock_weights: vec![],
            dock_layout_version: DOCK_LAYOUT_VERSION,
            dock_last_open: vec![DEFAULT_OPEN.iter().map(|s| s.to_string()).collect(), vec!["Properties".to_string()]],
            table_columns: Default::default(),
            table_widths: Default::default(),
            section_open: Default::default(),
            lib_columns: None,
            dock_right: DEFAULT_RIGHT.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// The panels of a fresh install, in icon order from the top: the left dock, then the right dock.
const DEFAULT_LEFT: [&str; 4] = ["General", "Projects", "PCB", "Components"];
const DEFAULT_RIGHT: [&str; 4] = ["Properties", "View Configuration", "Parameters", "Messages"];
/// The name the Notes panel was saved under before it became a tab of the Messages panel.
const OLD_NOTES_PANE: &str = "Notes";
/// The panels open at the first start: the General libraries and the project tree.
const DEFAULT_OPEN: [&str; 2] = ["General", "Projects"];
/// Current `dock_layout_version`: 1 = the default order, Notes in a group of its own below the right
/// dock's four; 2 = Notes is a tab of the Messages panel: no Notes panel, one group per side).
pub(super) const DOCK_LAYOUT_VERSION: u32 = 2;

/// The panel layout of a fresh install (`dock_layout`: name, side, group).
pub(super) fn default_dock_layout() -> Vec<(String, u8, u8)> {
    let left = DEFAULT_LEFT.iter().map(|n| (n.to_string(), 0, 0));
    let right = DEFAULT_RIGHT.iter().map(|n| (n.to_string(), 1, 0));
    left.chain(right).collect()
}

pub(crate) fn config_dir() -> PathBuf {
    // Tests never see the person's config folder: prefs, History and everything else go to a temp folder.
    if cfg!(test) {
        return std::env::temp_dir().join("pcbcraft-test-config");
    }
    config_dir_named(APP_NAME)
}

pub(super) fn config_dir_named(app: &str) -> PathBuf {
    if let Some(a) = std::env::var_os("APPDATA") {
        return PathBuf::from(a).join(app);
    }
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(x).join(app);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support").join(app)
    } else {
        home.join(".config").join(app)
    }
}

pub(super) fn documents_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Documents")
}

pub(super) fn default_dir() -> PathBuf {
    documents_dir().join(APP_NAME)
}

impl Prefs {
    pub(super) fn saved_mcp_port() -> u16 {
        Prefs::load().mcp_port
    }

    pub(super) fn load() -> Prefs {
        let read = |dir: PathBuf| {
            std::fs::read_to_string(dir.join("prefs.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Prefs>(&s).ok())
        };
        if let Some(mut p) = read(config_dir()) {
            p.migrate_recent();
            p.migrate_dock_layout();
            return p;
        }
        Prefs::default()
    }

    /// Settings saved before `recent_projects` existed: its list starts as the old project groups list.
    /// Entries in the system temp folder (recorded by an earlier build's tests) are dropped, and a
    /// single-project group is listed by its project file.
    fn migrate_recent(&mut self) {
        if let Some(cs) = self.lib_columns.take() {
            self.table_columns.entry("lib_components".to_string()).or_insert(cs);
        }
        if self.recent_projects.is_empty() {
            self.recent_projects = self.recent_groups.clone();
        }
        self.recent_projects.retain(|p| !super::start_page::in_temp_dir(Path::new(p)));
        self.recent_groups.retain(|p| !super::start_page::in_temp_dir(Path::new(p)));
        super::start_page::tidy_recent(&mut self.recent_projects);
    }

    /// Settings saved before `DOCK_LAYOUT_VERSION` are brought up to it, one step per version (version 0 gets
    /// the version-1 reorder first). Only the settings in memory change: they are saved as usual later.
    pub(super) fn migrate_dock_layout(&mut self) {
        if self.dock_layout_version >= DOCK_LAYOUT_VERSION {
            return;
        }
        if self.dock_layout_version < 1 {
            self.migrate_dock_v0_v1();
        }
        self.migrate_dock_v1_v2();
        self.dock_layout_version = DOCK_LAYOUT_VERSION;
    }

    /// Version 1 to 2: the Notes panel is gone (its list is the Notes tab of the Messages panel), so it leaves
    /// the layout, the open set, the heights and the rail buttons' sets; the second group of a side is gone
    /// too, so every panel is in group 0 (the order is kept).
    fn migrate_dock_v1_v2(&mut self) {
        self.dock_layout.retain(|(n, _, _)| n != OLD_NOTES_PANE);
        self.dock_layout.iter_mut().for_each(|e| e.2 = 0);
        self.dock_right.retain(|n| n != OLD_NOTES_PANE);
        if let Some(open) = self.dock_open.as_mut() {
            open.retain(|n| n != OLD_NOTES_PANE);
        }
        self.dock_weights.retain(|(n, _)| n != OLD_NOTES_PANE);
        self.dock_last_open.iter_mut().for_each(|s| s.retain(|n| n != OLD_NOTES_PANE));
    }

    /// Version 0 to 1: every panel goes to its default side and place (the earlier defaults and saves had
    /// Notes among the left panels). Which panels are open and their heights are kept (they are saved by
    /// name); the sets reopened by each rail's menu button follow their panels to the new side.
    fn migrate_dock_v0_v1(&mut self) {
        self.dock_layout = default_dock_layout();
        self.dock_right = self.dock_layout.iter().filter(|(_, side, _)| *side == 1).map(|(n, _, _)| n.clone()).collect();
        let side_of = |n: &str| self.dock_layout.iter().find(|(x, _, _)| x == n).map(|(_, s, _)| *s as usize);
        let mut last: Vec<Vec<String>> = vec![vec![], vec![]];
        for n in self.dock_last_open.iter().flatten() {
            if let Some(si) = side_of(n) {
                if !last[si].contains(n) {
                    last[si].push(n.clone());
                }
            }
        }
        if !self.dock_last_open.is_empty() {
            self.dock_last_open = last;
        }
        // Older files without `dock_open` opened the first panel of each group: that rule now gives General
        // and Properties, so the open set is written out as the agreed start set instead.
        if self.dock_open.is_none() {
            let mut open: Vec<String> = DEFAULT_OPEN.iter().map(|s| s.to_string()).collect();
            open.retain(|_| self.projects_on_start);
            self.dock_open = Some(open);
        }
    }

    /// Writes the settings file. Never under tests, nor when PCBCRAFT_NO_PREFS is set: the test suite used to
    /// overwrite the recent projects and the panel layout of the person. (Callers also skip this during
    /// screenshot runs, where the settings are the defaults.)
    /// Whether the settings file may be written by this process (false under tests and PCBCRAFT_NO_PREFS).
    pub(super) fn may_save() -> bool {
        !(cfg!(test) || std::env::var_os("PCBCRAFT_NO_PREFS").is_some())
    }

    pub(super) fn save(&self) {
        if !Self::may_save() {
            return;
        }
        let dir = config_dir();
        if std::fs::create_dir_all(&dir).is_ok() {
            if let Ok(s) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(dir.join("prefs.json"), s);
            }
        }
    }
}

/// The MCP port saved in the preferences (used by the `--mcp` bridge).
pub(crate) fn saved_mcp_port() -> u16 {
    Prefs::saved_mcp_port()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A prefs file saved before variants stopped being a default still reads: the old field is ignored
    /// and the other settings keep their values.
    #[test]
    fn an_old_prefs_file_with_default_variants_still_reads() {
        let old = r#"{"default_variants":"Prod set","default_rules":"HDI","default_outjob":"Assembly","units_mm":false}"#;
        let p: Prefs = serde_json::from_str(old).expect("the old prefs file reads");
        assert_eq!(p.default_rules, "HDI");
        assert_eq!(p.default_outjob, "Assembly");
        assert!(!p.units_mm);
        assert_eq!(p.default_template, "Standard A4", "missing fields take their defaults");
    }

    /// A prefs file saved when the schematics showed U still reads: the old `units_mm: false` (U) gives
    /// millimetres for the schematic, the board unit stays as it was, and no U can come back.
    #[test]
    fn old_u_prefs_read_schematics_in_millimetres() {
        let old: Prefs = serde_json::from_str(r#"{"units_mm":false}"#).expect("an older file reads");
        assert!(!old.sheet_inch, "U was not inches: the schematic shows mm");
        assert!(!old.units_mm, "the board keeps its mils");
        let mm: Prefs = serde_json::from_str(r#"{"units_mm":true}"#).expect("an older file reads");
        assert!(!mm.sheet_inch);
        let inch: Prefs = serde_json::from_str(r#"{"sheet_inch":true}"#).expect("a saved choice reads");
        assert!(inch.sheet_inch);
        assert!(Prefs::default().units_mm, "the board default is unchanged");
        assert!(!Prefs::default().sheet_inch, "the schematic default is millimetres");
    }

    /// The default library is PCBCraft when no value is saved, and a saved choice reads back.
    #[test]
    fn the_default_library_defaults_to_pcbcraft() {
        assert_eq!(Prefs::default().default_library, "PCBCraft");
        let old: Prefs = serde_json::from_str(r#"{"units_mm":false}"#).expect("an older file reads");
        assert_eq!(old.default_library, "PCBCraft");
        let saved: Prefs = serde_json::from_str(r#"{"default_library":"Team"}"#).expect("a saved choice reads");
        assert_eq!(saved.default_library, "Team");
    }

    /// A fresh install: General, Projects, PCB and Components on the left, Properties, View Configuration,
    /// Parameters and Messages on the right (no Notes panel: it is a tab of Messages); only General and
    /// Projects are open. An older file without a layout keeps its own (no layout:
    /// the old default places).
    #[test]
    fn fresh_prefs_dock_the_default_panels_with_general_and_projects_open() {
        let p = Prefs::default();
        assert_eq!(p.dock_layout_version, DOCK_LAYOUT_VERSION);
        let d = default_docks(
            &p.dock_layout,
            p.dock_open.as_deref(),
            &p.dock_right,
            p.projects_on_start,
            &p.dock_weights,
            &p.dock_last_open,
        );
        assert_eq!(d[0].panes, vec![Pane::General, Pane::Projects, Pane::Pcb, Pane::Components]);
        assert_eq!(d[1].panes, vec![Pane::Properties, Pane::ViewConfig, Pane::Parameters, Pane::Messages]);
        assert!(p.dock_layout.iter().all(|(_, _, g)| *g == 0), "one group per side");
        assert_eq!(d[0].open, vec![Pane::General, Pane::Projects]);
        assert!(d[1].open.is_empty(), "the right dock starts closed");
        assert_eq!(d[1].last_open, vec![Pane::Properties], "the right rail's button opens Properties");
        let old: Prefs = serde_json::from_str(r#"{"dock_right":["Properties"]}"#).expect("an older file reads");
        assert!(old.dock_layout.is_empty() && old.dock_open.is_none());
    }

    /// The panel fields of a prefs file saved before the dock layout was versioned (the layout the person had: Notes among the left
    /// panels, every panel open but Notes), as a minimal fixture without personal data.
    const OLD_DOCK_PREFS: &str = r#"{
        "dock_layout": [["General",0,0],["Projects",0,0],["Notes",0,0],["PCB",0,0],["Components",0,0],
                        ["Properties",1,0],["View Configuration",1,0],["Parameters",1,0],["Messages",1,0]],
        "dock_open": ["Components","PCB","Projects","General","Properties","View Configuration","Parameters","Messages"],
        "dock_right": ["Properties","View Configuration","Parameters","Messages"],
        "dock_weights": [["Projects",1.5],["General",0.5],["Components",1.0],["PCB",1.0],["Notes",2.0],
                         ["Properties",1.0],["View Configuration",1.0],["Parameters",1.0],["Messages",0.75]],
        "dock_last_open": [["Components","PCB","Projects","General","Notes"],["Properties","Messages"]]
    }"#;

    /// A version-0 layout is put in the new order once (v0 -> v1 -> v2): General, Projects, PCB, Components on
    /// the left; the four on the right; the Notes panel is gone. The open panels and the heights are kept, the
    /// sets reopened by the rail buttons follow their panels, and a second migration changes nothing.
    #[test]
    fn a_version_0_dock_layout_is_migrated_to_the_new_order() {
        let mut p: Prefs = serde_json::from_str(OLD_DOCK_PREFS).expect("an older file reads");
        assert_eq!(p.dock_layout_version, 0, "files without the field are version 0");
        p.migrate_dock_layout();
        assert_eq!(p.dock_layout_version, DOCK_LAYOUT_VERSION);
        let d = default_docks(
            &p.dock_layout,
            p.dock_open.as_deref(),
            &p.dock_right,
            p.projects_on_start,
            &p.dock_weights,
            &p.dock_last_open,
        );
        assert_eq!(d[0].panes, vec![Pane::General, Pane::Projects, Pane::Pcb, Pane::Components]);
        assert_eq!(d[1].panes, vec![Pane::Properties, Pane::ViewConfig, Pane::Parameters, Pane::Messages]);
        // the same panels are open (shown in icon order)
        assert_eq!(d[0].visible(|_| true), vec![Pane::General, Pane::Projects, Pane::Pcb, Pane::Components]);
        assert_eq!(
            d[1].visible(|_| true),
            vec![Pane::Properties, Pane::ViewConfig, Pane::Parameters, Pane::Messages]
        );
        // the heights are kept; the Notes panel's is dropped
        assert_eq!(d[0].weight_of(Pane::Projects), Some(1.5));
        assert_eq!(d[0].weight_of(Pane::General), Some(0.5));
        assert_eq!(d[1].weight_of(Pane::Messages), Some(0.75));
        assert!(p.dock_weights.iter().all(|(n, _)| n != "Notes"));
        // the rail's menu button sets follow their panels
        assert_eq!(d[0].last_open, vec![Pane::Components, Pane::Pcb, Pane::Projects, Pane::General]);
        assert_eq!(d[1].last_open, vec![Pane::Properties, Pane::Messages]);
        assert_eq!(p.dock_right, names(&["Properties", "View Configuration", "Parameters", "Messages"]));
        // once migrated, a layout the person changes later is left alone
        p.dock_layout.swap(0, 1);
        let before = p.dock_layout.clone();
        p.migrate_dock_layout();
        assert_eq!(p.dock_layout, before);
        // and the migrated prefs save and read back as the new version
        let q: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(q.dock_layout_version, DOCK_LAYOUT_VERSION);
        assert!(!q.dock_layout.iter().any(|(n, _, _)| n == "Notes"));
    }

    /// The panel fields of a prefs file saved with dock layout version 1: Notes first in a second group of the
    /// right side, open, with a height, in the right rail button's set.
    const V1_DOCK_PREFS: &str = r#"{
        "dock_layout_version": 1,
        "dock_layout": [["General",0,0],["Projects",0,0],["PCB",0,0],["Components",0,0],
                        ["Properties",1,0],["View Configuration",1,0],["Messages",1,0],["Parameters",1,0],["Notes",1,1]],
        "dock_open": ["Projects","Properties","Notes"],
        "dock_right": ["Properties","View Configuration","Messages","Parameters","Notes"],
        "dock_weights": [["Projects",1.5],["Notes",2.0],["Messages",0.75]],
        "dock_last_open": [["Projects"],["Notes","Properties"]]
    }"#;

    /// Version 1 to 2: the Notes panel leaves every saved list, the other panels keep their own order (the
    /// person's Messages above Parameters stays), open set and heights; the file reads without error.
    #[test]
    fn a_version_1_dock_layout_drops_the_notes_panel() {
        let mut p: Prefs = serde_json::from_str(V1_DOCK_PREFS).expect("a wave-21 file reads");
        // read as saved, before the migration, the Notes name is skipped harmlessly
        let d = default_docks(
            &p.dock_layout,
            p.dock_open.as_deref(),
            &p.dock_right,
            p.projects_on_start,
            &p.dock_weights,
            &p.dock_last_open,
        );
        assert_eq!(d[1].panes, vec![Pane::Properties, Pane::ViewConfig, Pane::Messages, Pane::Parameters]);
        p.migrate_dock_layout();
        assert_eq!(p.dock_layout_version, 2);
        let d = default_docks(
            &p.dock_layout,
            p.dock_open.as_deref(),
            &p.dock_right,
            p.projects_on_start,
            &p.dock_weights,
            &p.dock_last_open,
        );
        assert_eq!(d[0].panes, vec![Pane::General, Pane::Projects, Pane::Pcb, Pane::Components]);
        assert_eq!(
            d[1].panes,
            vec![Pane::Properties, Pane::ViewConfig, Pane::Messages, Pane::Parameters],
            "the person's order is kept"
        );
        assert_eq!(d[0].open, vec![Pane::Projects]);
        assert_eq!(d[1].open, vec![Pane::Properties]);
        assert_eq!(d[0].weight_of(Pane::Projects), Some(1.5));
        assert_eq!(d[1].weight_of(Pane::Messages), Some(0.75));
        assert_eq!(d[1].last_open, vec![Pane::Properties]);
        for list in [
            p.dock_layout.iter().map(|e| e.0.clone()).collect::<Vec<_>>(),
            p.dock_open.clone().unwrap(),
            p.dock_right.clone(),
            p.dock_weights.iter().map(|e| e.0.clone()).collect(),
            p.dock_last_open.concat(),
        ] {
            assert!(!list.iter().any(|n| n == "Notes"), "{list:?}");
        }
        assert!(p.dock_layout.iter().all(|(_, _, g)| *g == 0));
    }

    /// A file older still, without `dock_open`, migrates to the agreed start set (General and Projects).
    #[test]
    fn an_older_dock_layout_without_open_set_starts_with_general_and_projects() {
        let mut p: Prefs = serde_json::from_str(r#"{"dock_right":["Properties"]}"#).unwrap();
        p.migrate_dock_layout();
        let d = default_docks(
            &p.dock_layout,
            p.dock_open.as_deref(),
            &p.dock_right,
            p.projects_on_start,
            &p.dock_weights,
            &p.dock_last_open,
        );
        assert_eq!(d[0].open, vec![Pane::General, Pane::Projects]);
        assert!(d[1].open.is_empty());
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// The panel heights and the sets reopened by the rail's button are saved, and an older file
    /// without them reads with none (the panels then share the heights equally).
    #[test]
    fn panel_weights_and_last_open_sets_round_trip() {
        let mut p = Prefs::default();
        p.dock_weights = vec![("Properties".into(), 2.0), ("Messages".into(), 0.5)];
        p.dock_last_open = vec![vec!["Projects".into()], vec!["Properties".into(), "Messages".into()]];
        let q: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).expect("saved prefs read back");
        assert_eq!(q.dock_weights, p.dock_weights);
        assert_eq!(q.dock_last_open, p.dock_last_open);
        let old: Prefs = serde_json::from_str(r#"{"units_mm":false,"dock_open":["Messages"]}"#).expect("an older file reads");
        assert!(old.dock_weights.is_empty() && old.dock_last_open.is_empty());
        assert_eq!(old.dock_open.as_deref(), Some(&["Messages".to_string()][..]));
    }

    /// Tests never write the settings file: `save` is off under tests, and the config folder the tests
    /// see is a temp folder, so nothing they do can reach the person's prefs.json or History.
    #[test]
    fn prefs_are_never_saved_under_tests() {
        assert!(!Prefs::may_save(), "saving is off under tests");
        assert!(config_dir().starts_with(std::env::temp_dir()), "the config folder is a temp folder under tests");
        let mut changed = Prefs::default();
        changed.recent_projects = vec!["/tmp/should-not-be-saved/Board.PrjPcb".into()];
        let file = config_dir().join("prefs.json");
        let _ = std::fs::remove_file(&file);
        changed.save();
        assert!(!file.exists(), "save wrote nothing");
    }

    /// Recent entries in the system temp folder are dropped when the settings load.
    #[test]
    fn loading_drops_temp_entries_from_the_recent_lists() {
        let mut p = Prefs::default();
        p.recent_projects = vec![std::env::temp_dir().join("pcbcraft-x").join("Project Group 1.DsnWrk").display().to_string()];
        p.recent_groups = p.recent_projects.clone();
        p.migrate_recent();
        assert!(p.recent_projects.is_empty() && p.recent_groups.is_empty());
    }

    #[test]
    fn prefs_saved_with_the_removed_layers_panel_still_load() {
        // The Layers panel was removed: its name stays in the saved lists and is skipped when the docks are built.
        let old: Prefs = serde_json::from_str(r#"{"dock_open":["Layers","Properties"],"dock_right":["Layers","Properties"],"dock_last_open":[["Layers"],["Properties"]],"dock_weights":[["Layers",2.0]]}"#).expect("an older file reads");
        assert_eq!(old.dock_open.as_deref().map(|v| v.len()), Some(2));
        assert_eq!(old.dock_right.len(), 2);
    }
}

#[cfg(test)]
mod sel_filter_tests {
    use super::*;

    #[test]
    fn selection_filters_default_to_all_on_and_read_back_from_older_files() {
        let old: Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(old.sel_filter_pcb, [true; 13]);
        assert_eq!(old.sel_filter_sheet, [true; 12]);
        let mut p = Prefs::default();
        p.sel_filter_pcb[3] = false;
        let back: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(!back.sel_filter_pcb[3] && back.sel_filter_pcb[0]);
        assert_eq!(back.sel_filter_sheet, [true; 12]);
        assert_eq!(old.obj_vis_pcb, [true; 13], "a prefs file from before shows every kind");
        assert_eq!(old.obj_vis_sheet, [true; 12]);
        let mut q = Prefs::default();
        q.obj_vis_pcb[3] = false;
        q.obj_vis_sheet[1] = false;
        let back: Prefs = serde_json::from_str(&serde_json::to_string(&q).unwrap()).unwrap();
        assert!(!back.obj_vis_pcb[3] && back.obj_vis_pcb[0] && !back.obj_vis_sheet[1]);
    }

    #[test]
    fn tests_never_write_the_settings_file() {
        assert!(!Prefs::may_save());
    }
}

#[cfg(test)]
mod table_width_tests {
    use super::*;

    /// The widths of the plain tables (no column chooser) are saved in the preferences and read back as they were;
    /// a prefs file from before `table_widths` existed reads with none.
    #[test]
    fn plain_table_widths_round_trip_through_the_preferences() {
        let mut p = Prefs::default();
        p.table_widths.insert("stackup_cols_layers".to_string(), vec![30.0, 140.0, 0.0]);
        let back: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.table_widths.get("stackup_cols_layers"), Some(&vec![30.0, 140.0, 0.0]));
        let old: Prefs = serde_json::from_str(r#"{"units_mm":false}"#).unwrap();
        assert!(old.table_widths.is_empty());
        assert!(old.section_open.is_empty());
    }
}
