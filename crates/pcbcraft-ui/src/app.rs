mod actions;
mod edit_ui;
mod grids;
#[cfg(test)]
mod ink_2d_tests;
mod snippets;
mod view_persist;
pub(crate) mod window_controls;
pub(crate) use mcp_ext::ext_tools;
mod dialogs;
mod dlg_autoroute;
mod dlg_kicad_import;
mod dlg_power_symbols;
mod dlg_report;
mod dlg_rule_wizard;
mod dlg_stitching;
mod dlg_teardrops;
mod dock;
mod files;
mod find_bar;
mod kicad_files;
pub(crate) mod libsync_ui;
mod locations;
mod mcp_eco;
mod mcp_erc;
mod mcp_ext;
mod mcp_netlist;
mod menu_make;
mod multi_fp;
mod new_project;
mod notes_pane;
mod parameters_pane;
mod part_props;
#[cfg(test)]
mod pcb_reports;
mod prefs_ui2;
mod rails;
mod replace_dlg;
mod room_copy_dlg;
pub(crate) mod similar_section;
mod start_page;
pub(crate) use dialogs::DlgWin;
mod backup;
mod bar3d;
mod canvas_bar;
mod class_explorer;
#[cfg(test)]
mod clipboard_tests;
#[cfg(test)]
mod csheet_rooms_tests;
mod dlg_lib_pick;
mod dlg_paste_array;
pub(crate) mod draw_cmds;
mod drc_tab;
mod export_menu;
mod fp_canvas;
mod fp_canvas_3d;
mod fp_canvas_tools;
mod import_menu;
mod kicad_panel;
mod library_bar;
mod library_edit_bar;
mod live_sync;
mod mcp_align;
mod mcp_annotate;
mod mcp_ar2;
mod mcp_arcroute;
mod mcp_array;
mod mcp_assembly;
mod mcp_autoroute;
mod mcp_backup;
mod mcp_bom;
mod mcp_bus;
mod mcp_camview;
mod mcp_classes;
mod mcp_clearmatrix;
mod mcp_collide;
mod mcp_conn;
mod mcp_docfiles;
mod mcp_dp2;
mod mcp_drag;
mod mcp_drawing;
mod mcp_drc;
mod mcp_drill;
mod mcp_dxf;
mod mcp_ercmatrix;
mod mcp_fanout;
mod mcp_general;
mod mcp_geom;
mod mcp_gerber;
mod mcp_gerberx;
mod mcp_gloss;
mod mcp_hdi;
mod mcp_hier;
mod mcp_highlight;
mod mcp_idf;
mod mcp_impedance;
mod mcp_impwidth;
mod mcp_ipc2581;
mod mcp_ipc356;
mod mcp_job;
mod mcp_kicad3d;
mod mcp_kicadexport;
mod mcp_kicadfp;
mod mcp_kicadimport;
mod mcp_kicadlibs;
mod mcp_kicadpcb;
mod mcp_kicadproj;
mod mcp_kicadsch;
mod mcp_kicadsym;
mod mcp_length;
mod mcp_libedit;
mod mcp_libops;
mod mcp_libraries;
mod mcp_libstore;
#[cfg(test)]
mod mcp_live_tests;
mod mcp_maskpaste;
mod mcp_meshbuild;
mod mcp_meshload;
mod mcp_netexport;
mod mcp_nettie;
mod mcp_newproject;
mod mcp_odb;
mod mcp_origin;
mod mcp_outjob;
mod mcp_package;
mod mcp_padstack;
mod mcp_panel;
mod mcp_params;
mod mcp_parttypes;
mod mcp_pcbsel;
mod mcp_place2;
mod mcp_placement;
mod mcp_planes;
mod mcp_plot;
mod mcp_pour;
mod mcp_projlib;
mod mcp_reuse;
mod mcp_route;
mod mcp_routermode;
mod mcp_rules;
mod mcp_rulesdoc;
mod mcp_schobj;
mod mcp_schsel;
mod mcp_shield;
mod mcp_shove;
mod mcp_shove2;
mod mcp_similar;
mod mcp_stackup;
mod mcp_stackupdoc;
mod mcp_step;
mod mcp_stepin;
mod mcp_stepout;
mod mcp_teardrop;
mod mcp_testpoint;
mod mcp_textstyle;
mod mcp_tools;
mod mcp_tracks;
mod mcp_uguides;
mod mcp_ulivesync;
mod mcp_uproject;
mod mcp_usheettpl;
mod mcp_ustartpage;
mod mcp_vclasses;
mod mcp_viasout;
mod mcp_view3d;
mod mcp_vpoa;
mod mcp_vpob;
mod mcp_vrules;
mod mcp_wires;
mod mcp_wizard;
mod mcp_wks;
mod mcp_xsignal;
mod menus;
mod model_collect;
mod net_class_win;
pub(crate) mod panel_comp_preview;
mod panel_components;
mod panels;
mod part_type_ui;
mod place_selected;
mod po2_classes;
mod po_tabs_b;
mod prefs;
mod project_options;
mod project_options2;
#[cfg(test)]
mod rooms_ui_tests;
mod sym_canvas;
mod sym_canvas_tools;
mod toolbar;
mod undo;
mod view_assembly;
mod view_component;
mod view_drawing;
mod view_general;
mod view_lib_docs;
mod view_library;
mod view_outjob;
mod view_part_types;
mod view_rules;
mod view_rules_page;
mod view_rules_tree;
mod view_stackup;
mod view_stackup_imp;
mod view_stackup_parts;
mod view_stackup_props;
mod view_stackup_table;
mod view_stackup_via;
#[cfg(test)]
mod view_switch_tests;
mod view_template;
mod view_variants;

use actions::*;
use dock::*;
use files::*;
pub(crate) use prefs::saved_mcp_port;
use prefs::*;

use crate::keys;
use crate::library::{self, LibComponent, Library};
use crate::mcp;
use crate::model::*;
use crate::pcb::{self, PcbSel, PcbState, PcbTool};
use crate::project::libsync::{LibListRow, Placed};
use crate::project::store_ops::is_library_items;
use crate::script;
use crate::sheet::{self, Fit, Sel, SheetState, Tool};
use crate::ui_kit::{self, pal, HeaderAction, Icon};
use crate::units::Nm;
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, CursorIcon, FontId, Key, KeyboardShortcut, Layout, Rect, RichText, Sense, Stroke, StrokeKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) use crate::util::APP_NAME;

/// The program's icons (from the PCBCraft_logo folder).
const ICON_PNG: &[u8] = include_bytes!("../assets/icona.png");
const ICON_CLEAR_PNG: &[u8] = include_bytes!("../assets/icona_trasparente.png");
const LOGO_CLEAR_PNG: &[u8] = include_bytes!("../assets/logo_trasparente.png");

fn decode_png(bytes: &[u8]) -> Option<image::RgbaImage> {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok().map(|i| i.to_rgba8())
}

/// Window icon (taskbar / dock / title).
pub(crate) fn window_icon() -> Arc<egui::IconData> {
    let icon = decode_png(ICON_PNG)
        .map(|img| egui::IconData {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        })
        .unwrap_or_default();
    Arc::new(icon)
}

fn load_texture(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let img = decode_png(bytes)?;
    let size = [img.width() as usize, img.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color, egui::TextureOptions::LINEAR))
}

#[derive(Clone, Copy, PartialEq)]
enum MsgClass {
    Error,
    Warning,
    Info,
}

/// The Messages panel's class chips: which classes are listed (all on by default; kept while the app runs).
#[derive(Clone, Copy, PartialEq, Debug)]
struct MsgFilter {
    errors: bool,
    warnings: bool,
    infos: bool,
}

impl Default for MsgFilter {
    fn default() -> Self {
        MsgFilter {
            errors: true,
            warnings: true,
            infos: true,
        }
    }
}

impl MsgFilter {
    fn allows(&self, c: MsgClass) -> bool {
        match c {
            MsgClass::Error => self.errors,
            MsgClass::Warning => self.warnings,
            MsgClass::Info => self.infos,
        }
    }
}

struct Message {
    class: MsgClass,
    doc: String,
    source: String,
    text: String,
    time: String,
    doc_id: Option<u64>,
}

#[derive(Clone, Copy)]
enum RenameTarget {
    Project(usize),
    Doc(u64),
}

#[derive(Clone, Copy, PartialEq)]
enum NewKind {
    Sheet,
    Pcb,
    Bom,
    Script,
    Stackup,
    Rules,
    Library,
    Variants,
    OutJob,
    Drawing,
    Assembly,
}

/// State of the Shortcut Keys page while Preferences is open.
#[derive(Default)]
struct KeysUi {
    /// Command waiting for its new key.
    capture: Option<&'static str>,
    find: String,
    note: String,
}

enum Clip {
    /// Board objects (footprints with a copy of their definitions, tracks, ...), see `pcb::selection`.
    Board(Vec<pcb::selection::ClipItem>),
    /// Schematic objects of any kind (one or more), as a sheet holding only them (`sheet::selection::extract`).
    Group(Box<Sheet>),
}

enum Dialog {
    Rename {
        target: RenameTarget,
        text: String,
    },
    /// Edit > Jump > Location / Pad: "X,Y" or "R1-2" (`error` is the last refusal).
    JumpTo {
        text: String,
        error: Option<String>,
    },
    Save {
        path: String,
        copy: bool,
    },
    /// The Open window: the left actions, Recent Projects or the New Project page (File > Open).
    StartPage(start_page::StartState),
    /// Path of a KiCad import or export (File > Import / Export > KiCad ...).
    KicadPath {
        op: kicad_files::KicadOp,
        path: String,
    },
    /// File > Import > KiCad Project...: the import wizard after the path (`dlg_kicad_import`).
    KicadImport(Box<dlg_kicad_import::Wizard>),
    /// Edit > Slice Tracks: the cut line's start and end (x1, y1, x2, y2) in mm, as typed.
    SliceTracks {
        pts: [String; 4],
    },
    /// Replace Component for the designators of `doc` (see `replace_dlg`): the list, its preview, OK.
    ReplaceComponent {
        doc: u64,
        designators: Vec<String>,
        pick: replace_dlg::ReplacePick,
        rows: Vec<replace_dlg::ReplaceRow>,
    },
    PlacePart,
    PlaceComponent,
    /// Sheet Symbol (a tool choice): the schematic document the block stands for. `pick` indexes `choices`.
    PickSheetChild {
        choices: Vec<String>,
        pick: usize,
        sym: usize,
        filter: String,
    },
    Variants {
        pi: usize,
        new_name: String,
    },
    /// Update from General Library of project `pi`'s library: `count` copies would be replaced (after a confirmation).
    UpdateProjectLib {
        pi: usize,
        count: usize,
    },
    /// Properties > Library > Update on a row with local edits: the project copy's edits are replaced after a yes.
    LibConfirm {
        pi: usize,
        name: String,
        placed: Vec<Placed>,
    },
    /// Edit > Update From Libraries / Update Selected From Libraries: the out-of-sync components, ticked to update.
    LibUpdate {
        pi: usize,
        rows: Vec<LibListRow>,
        selected_only: bool,
    },
    ProjectOptions {
        pi: usize,
        st: Box<project_options::PoState>,
    },
    /// A read-only report of an Active Bar command (`dlg_report`): the report and the selected row.
    Report {
        rep: Box<dlg_report::Report>,
        sel: Option<usize>,
    },
    /// The new Project Options window: pages on the left, the page on the right.
    ProjectOptions2 {
        pi: usize,
        st: Box<project_options2::Po2State>,
    },
    /// Copy Room Format (board): the source room and the other rooms of its sheet, ticked to take the copy.
    CopyRoomFormat {
        source: String,
        rows: Vec<(String, bool)>,
        opts: crate::project::channels::CopyRoomOptions,
    },
    ProjectDocs {
        pi: usize,
    },
    /// Layer Stack Manager for the active board: edits a copy of its stackup until OK.
    LayerStack {
        draft: Stackup,
        sel: Option<usize>,
        note: String,
    },
    /// Object Class Explorer (Design > Classes): edits a copy of the class setup until OK.
    ClassExplorer(Box<class_explorer::ClassExplorer>),
    /// The class window of a net class (Classes section of a wire's or track's Properties): read-only.
    NetClass(Box<net_class_win::NetClassWin>),
    Help(u8),
    Preferences {
        page: String,
        find: String,
        draft: Box<Prefs>,
        open: HashSet<String>,
        keys: Box<KeysUi>,
    },
    /// The new Preferences window (`prefs_ui2`): the same draft, pages with a search and a header.
    PreferencesNew {
        page: String,
        find: String,
        draft: Box<Prefs>,
        keys: Box<KeysUi>,
    },
    /// Two or more windows are open and one is being closed: this window or everything?
    CloseAsk {
        win: usize,
    },
    About,
    /// Component editor (local or project library component, see `view_component.rs`).
    CompEdit(Box<view_component::CompEdit>),
    LibDelete {
        at: usize,
    },
    Mcp,
    /// Tools > Teardrops....
    Teardrops(dlg_teardrops::TeardropOpts),
    /// Schematic toolbar > Power > Customize...: the power port symbols being edited (`dlg_power_symbols.rs`).
    PowerSymbols(Box<dlg_power_symbols::PowerDlg>),
    /// Design > Rule Wizard...: the five steps of one new rule.
    RuleWizard(Box<dlg_rule_wizard::RuleWizard>),
    /// Tools > Via Stitching/Shielding > Add Stitching to Net....
    Stitching(dlg_stitching::StitchOpts),
    /// Add Shielding to Net....
    Shielding(dlg_stitching::ShieldingOpts),
    /// Remove ... Group with several groups to choose from: `items` = (index in `via_groups`, label).
    ViaGroups {
        kind: dlg_stitching::GroupKind,
        items: Vec<(usize, String)>,
        sel: usize,
    },
    /// Auto Route All...: the routing settings (`dlg_autoroute`).
    AutoRoute(dlg_autoroute::AutoRouteOpts),
    /// Route Bus...: the bus connections and parameters (`dlg_autoroute`).
    RouteBus(dlg_autoroute::BusOpts),
    /// Un-Route All: a yes/no before the board's copper goes.
    ConfirmUnrouteAll,
    /// File > Import > DXF Graphics / DXF Board Outline (ux-m-menus): the DXF layer and the board layer.
    DxfImport(Box<import_menu::DxfImport>),
    /// Edit > Paste Array... (ux-m-menus): grid or circular copies of the selected components.
    PasteArray(Box<dlg_paste_array::PasteArray>),
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Left,
    Editor,
    Right,
}

struct DocState {
    sheet: SheetState,
    pcb: PcbState,
    /// Output job documents: undo steps, selected rows, last run.
    outjob: view_outjob::OutJobUi,
    modified: bool,
    /// Undo history and selection of a Variants document.
    variants: view_variants::VariantsDoc,
    /// Undo / redo of a rules document: whole rule sets, before and after each edit.
    rules_undo: Vec<RuleSet>,
    rules_redo: Vec<RuleSet>,
    /// Undo history of a drawing document.
    drawing: view_drawing::DrawingHistory,
    /// Vias made by Add Stitching / Add Shielding, for their Remove ... Group commands. Not saved.
    via_groups: Vec<dlg_stitching::ViaGroup>,
    /// The Add Stitching to Net options last used on this board (kept while Edit Area draws, and for the next time).
    stitch_opts: Option<dlg_stitching::StitchOpts>,
    /// Whether a stack-up document can undo / redo (set by its view, read by the Edit menu).
    stack_hist: (bool, bool),
    /// Stacks before changes made from outside the view (MCP), for the view to take into its undo history.
    stack_pre: Vec<Stackup>,
    /// The document's saved display settings have been put into this state (`view_persist::sync_doc`).
    view_loaded: bool,
}

impl DocState {
    fn new() -> Self {
        DocState {
            sheet: SheetState::new(),
            pcb: PcbState::new(),
            outjob: Default::default(),
            modified: false,
            variants: Default::default(),
            rules_undo: vec![],
            rules_redo: vec![],
            drawing: Default::default(),
            via_groups: vec![],
            stitch_opts: None,
            stack_hist: (false, false),
            stack_pre: vec![],
            view_loaded: false,
        }
    }
}

pub struct WorkbenchApp {
    ws: Workspace,
    states: HashMap<u64, DocState>,
    /// Undo/redo history of each project library document.
    projlib_hist: HashMap<u64, crate::project::projlib_ops::LibHistory>,
    tabs: Vec<u64>,
    active: Option<u64>,
    messages: Vec<Message>,
    msg_filter: MsgFilter,
    msg_cursor: usize,
    /// The DRC tab of the Messages panel (see `drc_tab.rs`): the tab shown, the picked rows, and whether the
    /// table has the keyboard (Delete removes rows instead of board objects).
    drc_tab: drc_tab::DrcTab,
    docks: [Dock; 2],
    split: Option<Split>,
    focus: Focus,
    expanded: HashSet<String>,
    tree_sel: Option<String>,
    /// Edit > Find Text / Replace Text: the bar (None = closed).
    find_bar: Option<find_bar::FindBar>,
    compiled_ok: HashSet<String>,
    /// Per sheet (doc id): the project's net count and the sheet's ERC violations at the last validation (the
    /// Sheet Information of the document form).
    sheet_checks: HashMap<u64, (usize, usize)>,
    /// Board units: millimetres (true) or mils (the PCB's own display unit).
    units_mm: bool,
    /// Schematic lengths in inches (false: millimetres). From the preferences; the HUD box's unit tile flips it.
    sheet_inch: bool,
    prefs: Prefs,
    clipboard: Option<Clip>,
    /// The clipboard came from Cut: its first paste moves multi-part components (they keep their group).
    clip_cut: bool,
    recent_docs: Vec<u64>,
    lib_sel: usize,
    /// Component template the Components panel filters by ("" = All, see `panel_components::type_key`).
    lib_type: String,
    lib_find: String,
    /// The symbol the Components panel lists the components of (Properties' Choose...); None = all.
    lib_symbol: Option<String>,
    /// Counts the edits of every sheet of the workspace: the pin nets of Properties are filled again when it moves.
    sheet_edit_gen: u64,
    kicad: kicad_panel::KicadPanel,
    /// The libraries of the library folder; `lib` is the active one.
    libs: crate::library_set::Libraries,
    /// State of the open library documents, by document id.
    lib_docs: HashMap<u64, view_lib_docs::LibDocState>,
    /// The undo steps of the project tree (renames and moves of projects and documents).
    tree_steps: crate::history::Steps<undo::TreeSnap>,
    /// The Components panel shows the project's library (instead of `lib`).
    lib_project: bool,
    lib: Library,
    /// The user power port symbols, read from `PowerPorts.json` of the library folder `power_dir` (`power_ports.rs`).
    power_user: Vec<crate::model::SymbolDef>,
    /// The built-in power ports the user hid from the list and the toolbar (`PowerPorts.json`).
    power_hidden: Vec<String>,
    /// The edited schematic directive definitions (`PowerPorts.json`, the Directives tab of the window).
    power_dirs: Vec<crate::model::SymbolDef>,
    power_dir: Option<PathBuf>,
    logo_icon: Option<egui::TextureHandle>,
    logo_wide: Option<egui::TextureHandle>,
    mcp: Option<mcp::McpServer>,
    mcp_error: Option<String>,
    /// Set when an edit may have added a part or footprint without an id (see `dock.rs`).
    uids_dirty: bool,
    live: live_sync::LiveSync,
    mcp_log: Vec<(String, String, bool)>,
    dialog: Option<Dialog>,
    /// Window the dialog belongs to (0 = main window).
    dialog_win: usize,
    windows: Vec<ExtraWindow>,
    next_win: u64,
    /// Window being drawn right now (0 = main window).
    cur_win: usize,
    close_cur: bool,
    /// Window to close at the end of the frame (0 = main window: another one takes its place).
    close_window_req: Option<usize>,
    /// Closing everything: don't ask again.
    quitting: bool,
    ws_path: Option<PathBuf>,
    /// The workspace as the saved files hold it, at the last save or open (`backup::saved_state`). A clean
    /// exit deletes the backup copies only when the workspace still matches it.
    saved_state: Option<serde_json::Value>,
    status: String,
    /// The sidecar build that runs in the background (label, progress), see `model_collect`.
    model_job: Option<(String, Arc<crate::library_models::Job>)>,
    last_title: String,
    shot_path: Option<PathBuf>,
    /// Objects to copy in Copy Room Format; kept for the session (the dialog starts from it).
    copy_room_opts: crate::project::channels::CopyRoomOptions,
    /// Shift+F / Edit > Find Similar Objects was chosen: the next Find Similar section opens its drop-down.
    pub(super) similar_focus: bool,
    frame: u64,
    shot_sent_at: Option<u64>,
    /// When the screenshot started waiting for models still being read (see `handle_screenshot`).
    shot_wait: Option<std::time::Instant>,
    /// Component selection last seen per document by `cross_select_sync` (link key, designator).
    cross_last: HashMap<u64, BTreeSet<(u64, String)>>,
    /// When the last autosave check ran (see `autosave_tick`).
    autosave_at: std::time::Instant,
    /// What the stack-up sync last saw (`project::stackup_doc`).
    stack_watch: crate::project::stackup_doc::StackWatch,
}

fn find_doc(ws: &Workspace, id: u64) -> Option<&Document> {
    ws.projects.iter().flat_map(|p| p.docs.iter()).find(|d| d.id == id)
}

fn find_doc_mut(ws: &mut Workspace, id: u64) -> Option<&mut Document> {
    ws.projects.iter_mut().flat_map(|p| p.docs.iter_mut()).find(|d| d.id == id)
}

#[cfg(test)]
/// Test fixture: right of the demo's content, two named wires USB_P and USB_M with a
/// Differential Pair mark on each (USB_P has a Parameter Set of class HighSpeed too), a VCC wire with two Parameter
/// Sets (classes Power and Fast, project classes added here) and a D+ wire with a mark and no partner.
/// Returns the id of DemoBoard.SchDoc and the index of its USB_P wire (then USB_M, VCC, D+).
fn demo_directives(ws: &mut Workspace) -> Option<(u64, usize)> {
    let p = ws.projects.iter_mut().find(|p| p.name == "DemoBoard.PrjPcb")?;
    p.net_classes.push(crate::model::NetClass {
        name: "Power".into(),
        track_width: crate::units::Nm::from_mm(0.8),
        clearance: crate::units::Nm::from_mm(0.3),
        via_dia: crate::units::Nm::from_mm(1.2),
        via_hole: crate::units::Nm::from_mm(0.6),
    });
    for (name, w) in [("Fast", 0.2), ("HighSpeed", 0.12)] {
        let mut c = crate::model::NetClass::default_class();
        c.name = name.into();
        c.track_width = crate::units::Nm::from_mm(w);
        p.net_classes.push(c);
    }
    let mut out = None;
    for d in p.docs.iter_mut() {
        let id = d.id;
        if let (DocKind::Sheet(s), "DemoBoard.SchDoc") = (&mut d.kind, d.name.as_str()) {
            let at = |y: f32| vec![[800.0, y], [900.0, y]];
            let first = s.wires.len();
            s.wires.push(Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: at(200.0),
            });
            s.wires.push(Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: at(240.0),
            });
            s.wires.push(Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: at(320.0),
            });
            s.labels.push(NetLabel {
                locked: false,
                rot: 0,
                pos: [800.0, 200.0],
                text: "USB_P".into(),
                style: None,
            });
            s.labels.push(NetLabel {
                locked: false,
                rot: 0,
                pos: [800.0, 240.0],
                text: "USB_M".into(),
                style: None,
            });
            s.labels.push(NetLabel {
                locked: false,
                rot: 0,
                pos: [800.0, 320.0],
                text: "VCC".into(),
                style: None,
            });
            s.diff_marks.push(DiffPairMark {
                locked: false,
                pos: [850.0, 200.0],
                rot: 0,
            });
            s.diff_marks.push(DiffPairMark {
                locked: false,
                pos: [850.0, 240.0],
                rot: 0,
            });
            s.param_sets.push(ParamSet {
                locked: false,
                pos: [850.0, 320.0],
                rot: 0,
                class: "Power".into(),
            });
            s.no_ercs.push(NoErc {
                locked: false,
                suppress: vec![],
                color: None,
                pos: [900.0, 280.0],
            });
            s.param_sets.push(ParamSet {
                locked: false,
                pos: [880.0, 320.0],
                rot: 0,
                class: "Fast".into(),
            });
            s.param_sets.push(ParamSet {
                locked: false,
                pos: [880.0, 200.0],
                rot: 0,
                class: "HighSpeed".into(),
            });
            s.wires.push(Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: at(360.0),
            });
            s.labels.push(NetLabel {
                locked: false,
                rot: 0,
                pos: [800.0, 360.0],
                text: "D+".into(),
                style: None,
            });
            s.diff_marks.push(DiffPairMark {
                locked: false,
                pos: [850.0, 360.0],
                rot: 0,
            });
            out = Some((id, first));
        }
    }
    out
}

fn project_of(ws: &Workspace, id: u64) -> Option<usize> {
    ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == id))
}

fn doc_icon(kind: &DocKind) -> Icon {
    match kind {
        DocKind::Sheet(_) => Icon::Sch,
        DocKind::Pcb(_) => Icon::Pcb,
        DocKind::Bom => Icon::Bom,
        DocKind::Script(_) => Icon::Script,
        DocKind::Stackup(_) => Icon::Stackup,
        DocKind::Rules(_) => Icon::Rules,
        DocKind::Library(_) => Icon::ProjectLibrary,
        DocKind::Variants => Icon::VariantsDoc,
        DocKind::OutJob(_) => Icon::OutJob,
        DocKind::Drawing(_) => Icon::Drawing,
        DocKind::Assembly(_) => Icon::Assembly,
        DocKind::SheetTemplate(_) => Icon::Sch,
        DocKind::LibDoc(_) => Icon::ProjectLibrary,
    }
}

/// "[1] Name.SchDoc" for schematic sheets, plain name otherwise.
pub(crate) fn doc_label(project: &Project, d: &Document) -> String {
    if matches!(d.kind, DocKind::Sheet(_)) {
        let n = project
            .docs
            .iter()
            .filter(|x| matches!(x.kind, DocKind::Sheet(_)))
            .position(|x| x.id == d.id)
            .unwrap_or(0)
            + 1;
        format!("[{n}] {}", d.name)
    } else {
        d.name.clone()
    }
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}

impl WorkbenchApp {
    /// `open` names documents to open at start (`--open DemoBoard.PcbDoc`; add `:3d` for the 3D view).
    pub fn new(cc: &eframe::CreationContext<'_>, shot_path: Option<PathBuf>, open: Vec<String>) -> Self {
        ui_kit::setup_fonts(&cc.egui_ctx);
        ui_kit::apply_style(&cc.egui_ctx);
        // Screenshots always use the defaults so they don't depend on this computer's settings.
        let prefs = if shot_path.is_some() { Prefs::default() } else { Prefs::load() };
        let lib_dir = PathBuf::from(&prefs.library_dir);
        let mut libs = crate::library_set::Libraries::open(lib_dir, shot_path.is_none());
        libs.pick(&prefs.default_library);
        let lib = libs.open_lib(&libs.active);
        let mut app = WorkbenchApp::core(prefs, lib, shot_path);
        if let Some(n) = libs.notice.clone() {
            app.status = n;
        }
        app.libs = libs;
        app.logo_icon = load_texture(&cc.egui_ctx, "logo_icon", ICON_CLEAR_PNG);
        app.logo_wide = load_texture(&cc.egui_ctx, "logo_wide", LOGO_CLEAR_PNG);
        if app.shot_path.is_none() && app.prefs.reopen_last {
            if let Some(p) = app.prefs.recent_projects.first().map(PathBuf::from) {
                if p.exists() {
                    app.open_from(p);
                }
            }
        }
        if app.shot_path.is_none() {
            if let Some(p) = start_page::file_arg() {
                app.open_from(p);
            }
        }
        for name in open {
            // `:3d` opens the board's 3D view; `:1` its assembly view (only when an assembly holds the board).
            let (name, view3d, asm_view) = match name.strip_suffix(":3d") {
                Some(n) => (n.to_string(), true, false),
                None => match name.strip_suffix(":1") {
                    Some(n) => (n.to_string(), true, true),
                    None => (name, false, false),
                },
            };
            let id = app
                .ws
                .projects
                .iter()
                .flat_map(|p| p.docs.iter())
                .find(|d| d.name.eq_ignore_ascii_case(&name))
                .map(|d| d.id);
            if let Some(id) = id {
                app.open_doc(id);
                app.state(id).pcb.view3d = view3d;
                if asm_view {
                    // View 1 is the tab of the assembly that holds the board: activated by the first frame.
                    app.state(id).pcb.view_req = Some(crate::pcb::view_switch::BoardView::Assembly);
                }
            }
        }
        // Nothing open: the Open window shows the choices (New project, Select a project, recent ones).
        if app.shot_path.is_none() && app.ws.projects.is_empty() {
            app.dialog = Some(Dialog::StartPage(Default::default()));
        }
        if let Some(e) = app.lib.last_error.clone() {
            app.add_message(MsgClass::Warning, "Components", "Library", e, None);
        }
        if app.shot_path.is_none() {
            app.offer_newer_backup();
        }
        // The AI assistant connection starts with the app (never in --screenshot mode).
        if app.shot_path.is_none() && (app.prefs.mcp_enabled || std::env::args().any(|a| a == "--mcp-on")) {
            app.mcp_start(&cc.egui_ctx);
        }
        app
    }

    /// The app state without a window or textures: no MCP server, no files written (tests use it).
    fn core(prefs: Prefs, lib: Library, shot_path: Option<PathBuf>) -> Self {
        WorkbenchApp {
            copy_room_opts: Default::default(),
            ws: start_page::empty_workspace(),
            states: HashMap::new(),
            projlib_hist: HashMap::new(),
            tabs: vec![],
            active: None,
            messages: vec![],
            msg_filter: MsgFilter::default(),
            msg_cursor: 0,
            drc_tab: Default::default(),
            docks: default_docks(
                &prefs.dock_layout,
                prefs.dock_open.as_deref(),
                &prefs.dock_right,
                prefs.projects_on_start,
                &prefs.dock_weights,
                &prefs.dock_last_open,
            ),
            split: None,
            focus: Focus::Left,
            expanded: HashSet::new(),
            tree_sel: None,
            find_bar: None,
            compiled_ok: HashSet::new(),
            sheet_checks: HashMap::new(),
            units_mm: prefs.units_mm,
            sheet_inch: prefs.sheet_inch,
            prefs,
            clipboard: None,
            clip_cut: false,
            recent_docs: vec![],
            lib_sel: 0,
            lib_type: String::new(),
            lib_find: String::new(),
            lib_symbol: None,
            sheet_edit_gen: 0,
            kicad: Default::default(),
            libs: crate::library_set::Libraries::around(&lib),
            lib_docs: HashMap::new(),
            tree_steps: Default::default(),
            lib_project: false,
            lib,
            power_user: vec![],
            power_hidden: vec![],
            power_dirs: vec![],
            power_dir: None,
            logo_icon: None,
            logo_wide: None,
            mcp: None,
            mcp_error: None,
            uids_dirty: true,
            live: Default::default(),
            mcp_log: vec![],
            dialog: None,
            dialog_win: 0,
            windows: vec![],
            next_win: 1,
            cur_win: 0,
            close_cur: false,
            close_window_req: None,
            quitting: false,
            ws_path: None,
            saved_state: None,
            status: String::new(),
            model_job: None,
            last_title: String::new(),
            shot_path,
            similar_focus: false,
            frame: 0,
            shot_sent_at: None,
            shot_wait: None,
            cross_last: HashMap::new(),
            autosave_at: std::time::Instant::now(),
            stack_watch: Default::default(),
        }
    }

    /// A headless app with default preferences and no project, for tests.
    #[cfg(test)]
    pub(crate) fn new_headless() -> Self {
        WorkbenchApp::core(Prefs::default(), Library::open(std::env::temp_dir().join("PCBCraft"), false), None)
    }

    /// A headless app on the demo workspace (the DemoBoard fixture), for tests.
    #[cfg(test)]
    pub(crate) fn new_headless_demo() -> Self {
        let mut app = WorkbenchApp::new_headless();
        app.ws = demo_workspace();
        app.tree_sel = Some("p0".into());
        app.expanded = ["p1", "p1/var", "p1/src"].iter().map(|s| s.to_string()).collect();
        app
    }

    fn state(&mut self, id: u64) -> &mut DocState {
        let (w, d3, online) = (self.prefs.route_width, self.prefs.pcb_3d, self.prefs.online_drc);
        let (sel_pcb, sel_sheet) = (self.prefs.sel_filter_pcb, self.prefs.sel_filter_sheet);
        let (vis_pcb, vis_sheet) = (self.prefs.obj_vis_pcb, self.prefs.obj_vis_sheet);
        self.states.entry(id).or_insert_with(|| {
            let mut d = DocState::new();
            d.pcb.width = w;
            d.pcb.view3d = d3;
            d.pcb.online_drc = online;
            d.pcb.sel_filter = sel_pcb;
            d.sheet.filter = sel_sheet;
            d.pcb.obj_vis = vis_pcb;
            d.sheet.vis = vis_sheet;
            d
        })
    }

    /// Keeps the selection filters of every open document equal to the saved ones. A chip or the
    /// drop-down changes one document's filter; the first one that differs from the saved filter is
    /// the new value, saved and copied to the others.
    fn sync_sel_filters(&mut self) {
        if let Some(f) = self.states.values().map(|d| d.pcb.sel_filter).find(|f| *f != self.prefs.sel_filter_pcb) {
            self.prefs.sel_filter_pcb = f;
            self.prefs.save();
        }
        if let Some(f) = self.states.values().map(|d| d.sheet.filter).find(|f| *f != self.prefs.sel_filter_sheet) {
            self.prefs.sel_filter_sheet = f;
            self.prefs.save();
        }
        let (pcb, sheet) = (self.prefs.sel_filter_pcb, self.prefs.sel_filter_sheet);
        for d in self.states.values_mut() {
            d.pcb.sel_filter = pcb;
            d.sheet.filter = sheet;
        }
        // View Configuration > Object Visibility is saved with each document (`view_persist`); the active
        // document's last setting is kept as the start value of documents opened without one.
        let tag = self.kind_tag();
        if let Some(d) = self.active.and_then(|id| self.states.get(&id)) {
            if tag == 2 && d.pcb.obj_vis != self.prefs.obj_vis_pcb {
                self.prefs.obj_vis_pcb = d.pcb.obj_vis;
                self.prefs.save();
            } else if tag == 1 && d.sheet.vis != self.prefs.obj_vis_sheet {
                self.prefs.obj_vis_sheet = d.sheet.vis;
                self.prefs.save();
            }
        }
    }

    fn active_kind(&self) -> Option<&DocKind> {
        self.active.and_then(|id| find_doc(&self.ws, id)).map(|d| &d.kind)
    }

    /// 0 = nothing open, 1 = schematic, 2 = PCB, 3 = other document.
    fn kind_tag(&self) -> u8 {
        match self.active_kind() {
            None => 0,
            Some(DocKind::Sheet(_)) => 1,
            Some(DocKind::Pcb(_)) => 2,
            Some(_) => 3,
        }
    }

    /// Whether a project exists (the title bar's Project Options button needs one).
    pub(crate) fn has_project(&self) -> bool {
        workspace_has_project(&self.ws)
    }

    /// The project new documents go into: the active document's (not the hidden Library Items project),
    /// else the tree's, else the last visible project (a new one when there is none).
    fn active_project(&mut self) -> usize {
        let visible = |ws: &Workspace, pi: usize| pi < ws.projects.len() && !is_library_items(&ws.projects[pi]);
        if let Some(pi) = self.active.and_then(|id| project_of(&self.ws, id)).filter(|&pi| visible(&self.ws, pi)) {
            return pi;
        }
        if let Some(pi) = self
            .tree_sel
            .as_deref()
            .and_then(|s| s.strip_prefix('p'))
            .and_then(|s| s.split('/').next())
            .and_then(|s| s.parse::<usize>().ok())
        {
            if visible(&self.ws, pi) {
                return pi;
            }
        }
        if let Some(pi) = self.ws.projects.iter().rposition(|p| !is_library_items(p)) {
            return pi;
        }
        self.ws.projects.push(Project::new("Project1.PrjPcb".into()));
        self.ws.projects.len() - 1
    }

    fn active_project_name(&self) -> String {
        let pi = self.active.and_then(|id| project_of(&self.ws, id)).or_else(|| {
            self.tree_sel
                .as_deref()
                .and_then(|s| s.strip_prefix('p'))
                .and_then(|s| s.split('/').next())
                .and_then(|s| s.parse::<usize>().ok())
        });
        pi.and_then(|pi| self.ws.projects.get(pi)).map(|p| p.name.clone()).unwrap_or_default()
    }

    fn unique_name(&self, stem: &str, ext: &str) -> String {
        let mut n = 1;
        loop {
            let name = format!("{stem}{n}.{ext}");
            if !self.ws.projects.iter().flat_map(|p| p.docs.iter()).any(|d| d.name == name) {
                return name;
            }
            n += 1;
        }
    }

    fn add_doc(&mut self, pi: usize, kind: NewKind) -> u64 {
        // A project has one Variants document: a second one is refused and the existing one opened.
        if kind == NewKind::Variants {
            if let Some(id) = self.ws.projects[pi].docs.iter().find(|d| matches!(d.kind, DocKind::Variants)).map(|d| d.id) {
                self.info("Variants", "This project already has a Variants document; it is opened instead".into());
                self.open_doc(id);
                return id;
            }
        }
        let ext = project_doc_ext(kind);
        let (kind, name) = match kind {
            NewKind::Sheet => {
                let s = Sheet {
                    paper: self.prefs.default_paper.clone(),
                    grid: self.prefs.default_grid,
                    hotspot_snap: self.prefs.default_hotspot,
                    ..Sheet::default()
                };
                (DocKind::Sheet(Box::new(s)), self.unique_name("Sheet", "SchDoc"))
            }
            NewKind::Pcb => {
                let p = Pcb {
                    board_w: Nm::from_mm_f32(self.prefs.board_w),
                    board_h: Nm::from_mm_f32(self.prefs.board_h),
                    no_board: true,
                    ..Pcb::default()
                };
                (DocKind::Pcb(Box::new(p)), self.unique_name("PCB", "PcbDoc"))
            }
            NewKind::Bom => (DocKind::Bom, self.unique_name("BOM", "BomDoc")),
            NewKind::Script => (DocKind::Script(SCRIPT_TEMPLATE.into()), self.unique_name("Script", "pas")),
            _ => {
                let project = &self.ws.projects[pi];
                let kind = match kind {
                    NewKind::Stackup => new_stackup_doc(project),
                    NewKind::Rules => new_rules_doc(project),
                    NewKind::Library => new_library_doc(),
                    NewKind::Variants => new_variants_doc(),
                    NewKind::OutJob => new_outjob_doc(project),
                    NewKind::Drawing => new_drawing_doc(),
                    _ => new_assembly_doc(project),
                };
                (kind, project_doc_name(&self.ws, project, ext))
            }
        };
        let id = self.ws.next_id;
        self.ws.next_id += 1;
        self.ws.projects[pi].docs.push(Document { id, name, kind });
        self.state(id).modified = true;
        self.expanded.insert(format!("p{pi}"));
        self.expanded.insert(format!("p{pi}/src"));
        self.open_doc(id);
        id
    }

    fn open_doc(&mut self, id: u64) {
        if find_doc(&self.ws, id).is_none() {
            return;
        }
        let prev = self.active;
        if !self.tabs.contains(&id) {
            self.tabs.push(id);
        }
        self.state(id);
        self.active = Some(id);
        self.focus = Focus::Editor;
        self.tree_sel = Some(format!("d{id}"));
        // documents of the hidden Library Items project are not recent documents
        if project_of(&self.ws, id).is_some_and(|pi| !is_library_items(&self.ws.projects[pi])) {
            self.recent_docs.retain(|d| *d != id);
            self.recent_docs.insert(0, id);
            self.recent_docs.truncate(10);
        }
        // A split shows the newly opened document in its active half.
        if let Some(sp) = self.split.as_mut() {
            if !sp.docs.contains(&id) {
                let half = prev.and_then(|p| sp.docs.iter().position(|d| *d == p)).unwrap_or(0);
                sp.docs[half] = id;
            }
        }
    }

    fn add_message(&mut self, class: MsgClass, doc: &str, source: &str, text: String, doc_id: Option<u64>) {
        self.messages.push(Message {
            class,
            doc: doc.to_string(),
            source: source.to_string(),
            text,
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            doc_id,
        });
    }

    fn info(&mut self, source: &str, text: String) {
        let doc = self
            .active
            .and_then(|id| find_doc(&self.ws, id))
            .map(|d| d.name.clone())
            .unwrap_or_else(|| self.ws.name.clone());
        let id = self.active;
        self.add_message(MsgClass::Info, &doc, source, text, id);
    }

    fn show_messages(&mut self) {
        self.show_msg_tab(drc_tab::MsgTab::Messages);
    }

    /// Opens the Messages panel on its DRC tab.
    fn show_drc(&mut self) {
        self.show_msg_tab(drc_tab::MsgTab::Drc);
    }

    /// Opens the Messages panel on tab `tab` (Notes, Messages or DRC).
    fn show_msg_tab(&mut self, tab: drc_tab::MsgTab) {
        self.drc_tab.tab = tab;
        self.show_pane(Pane::Messages);
    }

    fn compile(&mut self, pi: usize) {
        let Some(project) = self.ws.projects.get(pi) else { return };
        let pname = project.name.clone();
        let mut found = vec![];
        for d in &project.docs {
            match &d.kind {
                DocKind::Sheet(s) => {
                    for (lvl, text) in sheet::check(s) {
                        let class = if lvl == 0 { MsgClass::Error } else { MsgClass::Warning };
                        found.push((class, d.name.clone(), text, Some(d.id)));
                    }
                }
                DocKind::Script(src) => {
                    let (b, e) = script::block_balance(&src.to_ascii_lowercase());
                    if b != e {
                        found.push((MsgClass::Error, d.name.clone(), format!("Unbalanced blocks: {b} Begin and {e} End"), Some(d.id)));
                    }
                }
                _ => {}
            }
        }
        // Electrical rules check of the schematics: netlist extraction, then ERC (standard settings).
        let netlist = crate::netlist::extract(project, &self.lib);
        let mut erc_per_sheet: HashMap<u64, usize> = HashMap::new();
        for v in crate::netlist::erc::check(project, &netlist, &project.erc_settings()) {
            let class = match v.level {
                crate::netlist::erc::ErcLevel::Error | crate::netlist::erc::ErcLevel::Fatal => MsgClass::Error,
                crate::netlist::erc::ErcLevel::Warning => MsgClass::Warning,
                crate::netlist::erc::ErcLevel::NoReport => continue,
            };
            let doc = v.at.as_ref().and_then(|l| project.docs.iter().find(|d| d.id == l.doc));
            if let Some(id) = doc.map(|d| d.id) {
                *erc_per_sheet.entry(id).or_insert(0) += 1;
            }
            found.push((class, doc.map_or(pname.clone(), |d| d.name.clone()), v.message, doc.map(|d| d.id)));
        }
        // The Sheet Information of each sheet: the project's nets and the ERC violations placed on that sheet.
        for d in project.docs.iter().filter(|d| matches!(d.kind, DocKind::Sheet(_))) {
            let erc_here = erc_per_sheet.get(&d.id).copied().unwrap_or(0);
            self.sheet_checks.insert(d.id, (netlist.nets.len(), erc_here));
        }
        let errors = found.iter().filter(|f| f.0 == MsgClass::Error).count();
        let warnings = found.iter().filter(|f| f.0 == MsgClass::Warning).count();
        for (class, doc, text, id) in found {
            self.add_message(class, &doc, "Compiler", text, id);
        }
        self.add_message(
            MsgClass::Info,
            &pname,
            "Compiler",
            format!("Validation finished: {errors} error(s), {warnings} warning(s)"),
            None,
        );
        if errors == 0 {
            self.compiled_ok.insert(pname.clone());
        } else {
            self.compiled_ok.remove(&pname);
        }
        self.status = format!("Validated {pname}");
        self.show_messages();
    }

    /// Tools > Design Rule Check: the legacy checks and the rule engine, results to Messages, HTML report written.
    fn drc(&mut self) {
        self.drc_with_report();
    }

    /// Sends schematic components that are missing on the board to the project's PCB.
    fn update_pcb(&mut self) {
        // Update PCB as an ECO: netlist -> changes -> all applied (with undo), messages posted.
        let pi = self.active_project();
        let Ok((pcb_id, _, _)) = self.eco_run(pi, None) else { return };
        self.open_doc(pcb_id);
        self.show_messages();
    }

    /// Selects the matching object in the other editor (schematic part <-> board footprint); see `mcp_highlight.rs`.
    fn cross_probe(&mut self) {
        let Some(id) = self.active else { return };
        self.status = match self.cross_probe_doc(id) {
            Ok(text) => text,
            Err(text) => text,
        };
    }

    /// Tools > Annotate / Reset Designators: project-wide, for the project of the active document.
    fn annotate(&mut self, reset: bool) {
        let Some(id) = self.active else { return };
        let Some(pi) = project_of(&self.ws, id) else { return };
        let pname = self.ws.projects[pi].name.clone();
        let text = if reset {
            let sheet_ids: Vec<u64> = self.ws.projects[pi]
                .docs
                .iter()
                .filter(|d| matches!(d.kind, DocKind::Sheet(_)))
                .map(|d| d.id)
                .collect();
            let mut n = 0;
            for sid in sheet_ids {
                self.state(sid);
                let st = self.states.get_mut(&sid).unwrap();
                if let Some(Document { kind: DocKind::Sheet(s), .. }) = find_doc_mut(&mut self.ws, sid) {
                    n += sheet::reset_designators(s, &mut st.sheet);
                    st.modified = true;
                }
            }
            format!("Reset {n} designator(s)")
        } else {
            // Back-annotation (Preferences > Schematic > General): linked board footprints follow too.
            let back = self.prefs.back_annotate;
            let (changes, board) = self.annotate_project(pi, sheet::annotate::AnnotateOrder::DownThenAcross, false, back);
            if board > 0 {
                format!(
                    "Annotation finished: {} designator(s) changed, {board} board footprint(s) renamed",
                    changes.len()
                )
            } else {
                format!("Annotation finished: {} designator(s) changed", changes.len())
            }
        };
        self.add_message(MsgClass::Info, &pname, "Annotate", text, Some(id));
        self.show_messages();
    }

    fn run_script(&mut self) {
        let target = self
            .active
            .and_then(|id| find_doc(&self.ws, id))
            .filter(|d| matches!(d.kind, DocKind::Script(_)))
            .or_else(|| {
                self.ws
                    .projects
                    .iter()
                    .flat_map(|p| p.docs.iter())
                    .find(|d| matches!(d.kind, DocKind::Script(_)))
            })
            .map(|d| (d.id, d.name.clone(), if let DocKind::Script(s) = &d.kind { s.clone() } else { String::new() }));
        let Some((id, name, src)) = target else {
            self.status = "There is no script to run".into();
            return;
        };
        let (out, problems) = script::run(&src);
        for p in &problems {
            self.add_message(MsgClass::Error, &name, "Script", p.clone(), Some(id));
        }
        if out.is_empty() && problems.is_empty() {
            self.add_message(MsgClass::Info, &name, "Script", "Script ran with no output".into(), Some(id));
        }
        for line in out {
            self.add_message(MsgClass::Info, &name, "Script", line, Some(id));
        }
        self.status = format!("Ran {name}");
        self.show_messages();
    }

    fn with_sheet(&mut self, f: impl FnOnce(&mut Sheet, &mut SheetState) -> bool) {
        let Some(id) = self.active else { return };
        self.state(id);
        let st = self.states.get_mut(&id).unwrap();
        if let Some(Document { kind: DocKind::Sheet(s), .. }) = find_doc_mut(&mut self.ws, id) {
            if f(s, &mut st.sheet) {
                st.modified = true;
            }
        }
    }

    fn with_pcb(&mut self, f: impl FnOnce(&mut Pcb, &mut PcbState) -> bool) {
        let Some(id) = self.active else { return };
        self.state(id);
        let st = self.states.get_mut(&id).unwrap();
        if let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc_mut(&mut self.ws, id) {
            if f(p, &mut st.pcb) {
                st.modified = true;
                st.pcb.edit_gen += 1;
                pcb::reconcile_shape(p, &mut st.pcb);
                if st.pcb.online_drc {
                    pcb::drc_view::note_edit(&mut st.pcb);
                }
            }
        }
    }

    /// (has selection, can undo, can redo, clipboard fits this document). Selection and clipboard are
    /// for a schematic or a board; undo and redo follow the active document's own history.
    fn edit_state(&self) -> (bool, bool, bool, bool) {
        let Some(id) = self.active else { return (false, false, false, false) };
        let (can_undo, can_redo) = self.doc_history_flags();
        let (tree_undo, tree_redo) = self.tree_history_flags();
        let (can_undo, can_redo) = (can_undo || tree_undo, can_redo || tree_redo);
        if let Some(DocKind::SheetTemplate(_)) = self.active_kind() {
            let (sel, clip) = view_template::clip_state(id);
            return (sel, can_undo, can_redo, clip);
        }
        let st = self.states.get(&id);
        match (self.kind_tag(), st) {
            (1, Some(st)) => (st.sheet.sel != Sel::None, can_undo, can_redo, matches!(self.clipboard, Some(Clip::Group(_)))),
            (2, Some(st)) => (st.pcb.sel != PcbSel::None, can_undo, can_redo, matches!(self.clipboard, Some(Clip::Board(_)))),
            _ => (false, can_undo, can_redo, false),
        }
    }

    /// (can undo, can redo) of document `id`: the history Edit > Undo and Redo use for it (the same
    /// histories as `undo::history_step` steps). `st` is the document's state, when it has one yet.
    fn history_flags(&self, id: u64, st: Option<&DocState>) -> (bool, bool) {
        let Some(kind) = find_doc(&self.ws, id).map(|d| &d.kind) else {
            return (false, false);
        };
        let flags = |u: bool, r: bool| (u, r);
        match (kind, st) {
            (DocKind::Sheet(_), Some(st)) => flags(!st.sheet.undo.is_empty(), !st.sheet.redo.is_empty()),
            (DocKind::Pcb(_), Some(st)) => flags(!st.pcb.undo.is_empty(), !st.pcb.redo.is_empty()),
            (DocKind::Rules(_), Some(st)) => flags(!st.rules_undo.is_empty(), !st.rules_redo.is_empty()),
            (DocKind::Stackup(_), Some(st)) => st.stack_hist,
            (DocKind::OutJob(_), Some(st)) => st.outjob.history_flags(),
            (DocKind::Variants, Some(st)) => st.variants.history_flags(),
            (DocKind::Assembly(_), Some(st)) => (!st.pcb.asm.undo.is_empty(), !st.pcb.asm.redo.is_empty()),
            (DocKind::Drawing(_), Some(st)) => (!st.drawing.undo.is_empty(), !st.drawing.redo.is_empty()),
            (DocKind::SheetTemplate(_), _) => view_template::history_flags(id),
            (DocKind::Library(_), _) => self.projlib_hist.get(&id).map_or((false, false), |h| (!h.undo.is_empty(), !h.redo.is_empty())),
            (DocKind::LibDoc(_), _) => self.lib_history_flags(id),
            _ => (false, false),
        }
    }

    /// Why the selected schematic parts cannot be deleted (a connected part of a multi-part component), if they cannot.
    fn sheet_delete_refusal(&self) -> Option<String> {
        let id = self.active?;
        let st = self.states.get(&id)?;
        let Some(DocKind::Sheet(s)) = find_doc(&self.ws, id).map(|d| &d.kind) else {
            return None;
        };
        let parts: Vec<usize> = sheet::selection::current(&st.sheet)
            .into_iter()
            .filter_map(|x| if let Sel::Part(i) = x { Some(i) } else { None })
            .collect();
        sheet::multipart::delete_refusal(s, &parts)
    }

    fn copy_selection(&mut self) -> bool {
        let Some(id) = self.active else { return false };
        let Some(st) = self.states.get(&id) else { return false };
        let clip = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => {
                // Every kind of schematic object goes through the same group clipboard.
                let set = sheet::selection::current(&st.sheet);
                (!set.is_empty()).then(|| Clip::Group(Box::new(sheet::selection::extract(s, &set))))
            }
            Some(DocKind::Pcb(p)) => {
                let items = pcb::selection::copy_objects(p, &pcb::selection::selected(&st.pcb));
                (!items.is_empty()).then_some(Clip::Board(items))
            }
            _ => None,
        };
        let ok = clip.is_some();
        if ok {
            self.clipboard = clip;
            self.clip_cut = false;
            self.status = "Copied to the clipboard".into();
        }
        ok
    }

    fn paste(&mut self) {
        match &self.clipboard {
            Some(Clip::Group(g)) => {
                let clip = (**g).clone();
                // A cut is pasted once as a move (its designators stay); later pastes are copies with new designators.
                // The copy follows the pointer on the sheet until a click places it (`SheetState::paste`).
                let moved = std::mem::take(&mut self.clip_cut);
                self.with_sheet(|_, st| {
                    st.paste = Some(sheet::PasteJob {
                        clip,
                        moved,
                        others: st.other_designators.clone(),
                    });
                    false
                });
            }
            Some(Clip::Board(items)) => {
                let items = items.clone();
                self.with_pcb(|p, st| {
                    let at = st.cursor;
                    pcb::selection::paste_objects(p, st, &items, at)
                });
            }
            None => self.status = "The clipboard is empty".into(),
        }
    }

    fn selection_text(&self) -> Option<String> {
        let id = self.active?;
        let st = self.states.get(&id)?;
        match &find_doc(&self.ws, id)?.kind {
            DocKind::Sheet(s) => match st.sheet.sel {
                Sel::Part(i) => s.parts.get(i).map(|p| format!("{} {} ({})", p.designator, p.value, p.symbol)),
                Sel::Label(i) => s.labels.get(i).map(|l| l.text.clone()),
                Sel::Wire(i) => s.wires.get(i).map(|w| format!("Wire with {} vertices", w.points.len())),
                _ => None,
            },
            DocKind::Pcb(p) => match st.pcb.sel {
                PcbSel::Fp(i) => p.footprints.get(i).map(|f| format!("{} {} ({})", f.designator, f.comment, f.footprint)),
                _ => pcb::measure_selected(p, &st.pcb),
            },
            _ => None,
        }
    }

    fn open_preferences(&mut self, page: &str, expand: &[&str]) {
        self.dialog = Some(prefs_ui2::make_prefs_dialog(self.prefs.classic_preferences, page, self.prefs.clone(), expand));
    }

    /// Closes the whole program (every window).
    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
    }

    // ------------------------------------------------------------ chrome

    pub(crate) fn resize_handles(ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let r = ctx.screen_rect();
        let m = 5.0;
        let (l, rt, t, b) = (pos.x < r.min.x + m, pos.x > r.max.x - m, pos.y < r.min.y + m, pos.y > r.max.y - m);
        use egui::ResizeDirection as D;
        let dir = match (l, rt, t, b) {
            (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNwSe)),
            (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNeSw)),
            (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeNeSw)),
            (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeNwSe)),
            (true, ..) => Some((D::West, CursorIcon::ResizeHorizontal)),
            (_, true, ..) => Some((D::East, CursorIcon::ResizeHorizontal)),
            (_, _, true, _) => Some((D::North, CursorIcon::ResizeVertical)),
            (_, _, _, true) => Some((D::South, CursorIcon::ResizeVertical)),
            _ => None,
        };
        if let Some((d, icon)) = dir {
            ctx.set_cursor_icon(icon);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
            }
        }
    }

    /// Reports finished measure-tool clicks in Messages.
    fn collect_measurements(&mut self) {
        let Some(id) = self.active else { return };
        let mm = self.units_mm;
        let Some(st) = self.states.get_mut(&id) else { return };
        // The measurement in progress stays on its canvas (HUD box); the status bar shows the same values.
        // Board: mm or mil. Schematic: the sheet's unit.
        let board_line = if let Some(rp) = st.pcb.reposition.as_ref() {
            Some(pcb::reposition::status_line(rp))
        } else if matches!(st.pcb.tool, pcb::PcbTool::Measure | pcb::PcbTool::MeasureAngle) {
            pcb::measure::status_line(st.pcb.tool, &st.pcb.measure, st.pcb.cursor, &|v| pcb::fmt_mm(v, mm))
        } else {
            None
        };
        let sheet_line = if st.sheet.tool == sheet::Tool::Measure {
            let (smm, unit) = (st.sheet.units_mm, st.sheet.unit_mm());
            pcb::measure::status_line(pcb::PcbTool::Measure, &st.sheet.measure, None, &|v| sheet::sheet_units_label(v, smm, unit))
        } else {
            None
        };
        if let Some(line) = sheet_line.or(board_line) {
            self.status = line;
        }
    }
}

fn p2v(a: [f32; 2]) -> egui::Pos2 {
    pos2(a[0], a[1])
}

impl eframe::App for WorkbenchApp {
    // Transparent, so the rounded corners of the windows show what is behind them.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.tab_select(ctx, raw_input);
    }

    /// The program is closing normally: with nothing unsaved, the older copies of the workspace go
    /// (`clean_exit`). A crash never gets here, so its copies stay for the next start.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.clean_exit();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // `${LIB}` in a footprint shown by any editor or preview resolves against the open library.
        crate::mesh3d::model_paths::set_active_library_dir(self.active_library_folder());
        dialogs::DlgWin::set_shot_mode(ctx, self.shot_path.is_some());
        // The tables take their saved widths from the preferences (plain tables have no column state of their own).
        crate::ui_kit::table::seed_plain_widths(ctx, &self.prefs.table_widths);
        crate::ui_kit::seed_section_states(ctx, &self.prefs.section_open);
        crate::ui_kit::table::seed_column_sets(ctx, &self.prefs.table_columns);
        self.mcp_pump(ctx);
        self.autosave_tick(ctx);
        self.sync_sel_filters();
        self.sync_view_settings();
        // The footprint 3D view resolves model paths the way the app does (${LIB} and the other variables).
        let mctx = self.model_ctx();
        ctx.data_mut(|d| d.insert_temp(egui::Id::new(fp_canvas_3d::MODEL_CTX_KEY), mctx));
        // Closing the main window with other windows open: ask what to close.
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && !self.windows.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::CloseAsk { win: 0 });
            self.dialog_win = 0;
        }
        self.cur_win = 0;
        self.drc_pump(ctx);
        self.draw_window(ctx);
        // The progress window of the active board's rule check (after a short delay, with Cancel).
        if let Some(st) = self.active.and_then(|id| self.states.get_mut(&id)) {
            pcb::drc_view::progress_window(ctx, &mut st.pcb);
        }
        if self.sync_stackup_docs() {
            ctx.request_repaint();
        }
        self.resolve_sheet_pick();
        if self.cross_select_sync() {
            ctx.request_repaint();
        }
        self.handle_screenshot(ctx);

        // Extra windows: each shows the whole interface for its own documents.
        let mut i = 0;
        while i < self.windows.len() {
            let vid = self.windows[i].vid;
            let builder = egui::ViewportBuilder::default()
                .with_title(APP_NAME)
                .with_inner_size([1200.0, 780.0])
                .with_min_inner_size([720.0, 480.0])
                .with_decorations(false)
                .with_transparent(true);
            let builder = match self.windows[i].at.take() {
                Some(at) => builder.with_position(at),
                None => builder,
            };
            self.close_cur = false;
            ctx.show_viewport_immediate(vid, builder, |ctx, _class| {
                self.swap_view(i);
                self.cur_win = i + 1;
                self.draw_window(ctx);
                if ctx.input(|inp| inp.viewport().close_requested()) && !self.quitting {
                    // the system close button of an extra window: ask too (there are 2+ windows)
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    self.dialog = Some(Dialog::CloseAsk { win: i + 1 });
                    self.dialog_win = i + 1;
                }
                self.cur_win = 0;
                self.swap_view(i);
            });
            if self.close_window_req == Some(i + 1) {
                self.close_window_req = None;
                self.close_cur = true;
            }
            if self.close_cur {
                self.windows.remove(i);
                if self.dialog_win == i + 1 {
                    self.dialog = None;
                    self.dialog_win = 0;
                } else if self.dialog_win > i + 1 {
                    self.dialog_win -= 1;
                }
                self.close_cur = false;
            } else {
                i += 1;
            }
        }

        // "Close this window only" on the main window: the first other window takes its place.
        if self.close_window_req == Some(0) {
            self.close_window_req = None;
            if !self.windows.is_empty() {
                self.swap_view(0);
                self.windows.remove(0);
                if self.dialog_win > 0 {
                    self.dialog_win -= 1;
                }
            }
        }
        self.close_window_req = None;
        // A table's column arrangement changed and the mouse was let go: keep it in the preferences.
        // The plain tables' dragged widths go into the preferences the same way.
        for (id, w) in crate::ui_kit::table::take_plain_widths(ctx) {
            self.prefs.table_widths.insert(id, w);
        }
        // Sections opened or shut this frame: kept in the preferences.
        let sections = crate::ui_kit::take_section_states(ctx);
        if !sections.is_empty() {
            self.prefs.section_open.extend(sections);
            self.prefs.save();
        }
        for (id, set) in crate::ui_kit::table::take_column_sets(ctx) {
            self.prefs.table_columns.insert(id, set);
        }
        if crate::ui_kit::table::take_columns_save(ctx) {
            self.prefs.save();
        }
    }
}

/// True when the workspace holds at least one project.
pub(crate) fn workspace_has_project(ws: &crate::model::Workspace) -> bool {
    ws.projects.iter().any(|p| !is_library_items(p))
}

/// Test fixture: a project "CSheetDemo.PrjPcb" with Top.SchDoc holding two component sheets
/// that link "Temperature Sensor.SchDoc" (an output port TEMP_OUT, R1, C1 and a local net SIG between them),
/// and a third component sheet whose document was deleted (drawn disabled, "missing sheet").
#[cfg(test)]
pub(crate) fn demo_component_sheets(ws: &mut Workspace) {
    use crate::model::{Document, OffSheet, Part, Port, PortIo, Sheet, SheetColours, SheetEntry, SheetLink, SheetSymbol, Wire};
    let mut next = ws.next_id.max(1000);
    let mut id = || {
        next += 1;
        next
    };
    let (top_id, child_id) = (id(), id());
    let part = |uid: u64, sym: &str, des: &str, x: f32, y: f32| Part {
        uid,
        symbol: sym.into(),
        pos: [x, y],
        designator: des.into(),
        value: "10k".into(),
        ..Default::default()
    };
    let mut child = Sheet {
        parts: vec![part(0, "Resistor", "R1", 60.0, 40.0), part(0, "Capacitor", "C1", 120.0, 40.0)],
        wires: vec![Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[80.0, 40.0], [100.0, 40.0]],
        }],
        ports: vec![Port {
            locked: false,
            pos: [160.0, 40.0],
            name: "TEMP_OUT".into(),
            io: PortIo::Output,
            rot: 0,
            width: 40.0,
            style: None,
        }],
        ..Sheet::default()
    };
    child.ensure_defs();
    let mut top = Sheet::default();
    let sym = |des: &str, child_name: &str, link: SheetLink, y: f32| SheetSymbol {
        locked: false,
        pos: [100.0, y],
        size: [80.0, 60.0],
        designator: des.into(),
        child: child_name.into(),
        entries: Vec::<SheetEntry>::new(),
        colours: SheetColours::default(),
        link,
    };
    top.sheet_symbols = vec![
        sym(
            "S1",
            "Temperature Sensor.SchDoc",
            SheetLink {
                doc: child_id,
                order: 1,
                ..Default::default()
            },
            40.0,
        ),
        sym(
            "S2",
            "Temperature Sensor.SchDoc",
            SheetLink {
                doc: child_id,
                order: 2,
                ..Default::default()
            },
            160.0,
        ),
        sym(
            "S3",
            "Old Board.SchDoc",
            SheetLink {
                doc: 999_999,
                order: 3,
                missing: true,
                ..Default::default()
            },
            280.0,
        ),
    ];
    top.ensure_defs();
    let docs = vec![
        Document {
            id: top_id,
            name: "Top.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(top)),
        },
        Document {
            id: child_id,
            name: "Temperature Sensor.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(child)),
        },
    ];
    let mut p = Project::new("CSheetDemo.PrjPcb".into());
    p.docs = docs;
    // Off-sheet connector on the child: a global name, never suffixed.
    if let DocKind::Sheet(s) = &mut p.docs[1].kind {
        s.off_sheets.push(OffSheet {
            locked: false,
            pos: [170.0, 60.0],
            name: "VCC".into(),
            rot: 0,
            style: None,
        });
    }
    ws.next_id = next + 1;
    ws.projects.push(p);
    demo_csheet_board(ws);
}

/// The board of the component sheet demo: CSheetDemo.PcbDoc, 60 x 40 mm, with "Create Room" ticked for
/// Temperature Sensor.SchDoc. Update PCB makes the rooms "Temperature Sensor_A" and "_B" (one per instance).
/// The parts of instance A are laid out with one track between R1_A and C1_A on their local net; the rooms
/// are made again after that so each fits its placed parts (instance B stays where Update PCB parked it).
#[cfg(test)]
pub(crate) fn demo_csheet_board(ws: &mut Workspace) {
    use crate::library::Library;
    use crate::model::Footprint;
    use crate::units::{Nm, Pt};
    let Some(pi) = ws.projects.iter().position(|p| p.name == "CSheetDemo.PrjPcb") else {
        return;
    };
    ws.projects[pi].options.class_gen.sheet_mut("Temperature Sensor.SchDoc").rooms = true;
    let lib = Library::open(std::env::temp_dir().join("PCBCraft-csheet-demo"), false);
    let board_id = ws.next_id.max(1000);
    ws.next_id = board_id + 1;
    let board = Pcb {
        board_w: Nm::from_mm(60.0),
        board_h: Nm::from_mm(40.0),
        ..Pcb::default()
    };
    ws.projects[pi].docs.push(Document {
        id: board_id,
        name: "CSheetDemo.PcbDoc".into(),
        kind: DocKind::Pcb(Box::new(board)),
    });
    csheet_eco(ws, pi, &lib);
    // Instance A laid out, then its rooms made again so they fit the parts (the members are kept by Update PCB).
    let with_board = |ws: &mut Workspace, f: &mut dyn FnMut(&mut Pcb)| {
        if let Some(Document { kind: DocKind::Pcb(b), .. }) = ws.projects[pi].docs.iter_mut().find(|d| d.name == "CSheetDemo.PcbDoc") {
            f(b);
        }
    };
    with_board(ws, &mut |b: &mut Pcb| {
        for f in b.footprints.iter_mut() {
            let at = match f.designator.as_str() {
                "R1_A" => Some([12.0, 14.0]),
                "C1_A" => Some([22.0, 14.0]),
                _ => None,
            };
            if let Some([x, y]) = at {
                f.pos = [Nm::from_mm(x), Nm::from_mm(y)];
                f.rot_deg = 0.0;
            }
        }
        b.rooms.retain(|r| r.sheet.is_empty());
    });
    csheet_eco(ws, pi, &lib);
    // One track on the net that R1_A and C1_A share (the wire between them), from pad to pad.
    with_board(ws, &mut |b: &mut Pcb| {
        let idx = |des: &str| b.footprints.iter().position(|f| f.designator == des);
        let (Some(ir), Some(ic)) = (idx("R1_A"), idx("C1_A")) else { return };
        let common = b.footprints[ir]
            .pad_nets
            .iter()
            .map(|(_, n)| *n)
            .find(|n| !n.is_none() && b.footprints[ic].pad_nets.iter().any(|(_, m)| m == n));
        let Some(net) = common else { return };
        let pad_on = |b: &Pcb, f: &Footprint| -> Option<Pt> {
            let def = b.def_of(f)?;
            let at = crate::pcb::pads_world(b, f);
            def.pads
                .iter()
                .zip(at)
                .find(|(p, _)| b.pad_net(f, &p.number) == net)
                .map(|(_, w)| [Nm::from_mm_f32(w.x), Nm::from_mm_f32(w.y)])
        };
        if let (Some(a), Some(c)) = (pad_on(b, &b.footprints[ir]), pad_on(b, &b.footprints[ic])) {
            b.tracks.push(crate::model::Track {
                locked: false,
                layer: crate::model::Layer::Top,
                width: Nm::from_mm(0.25),
                points: vec![a, c],
                net,
            });
        }
    });
}

/// The Copy Room Format and room move steps of the component sheet demo, on CSheetDemo.PcbDoc: `copy` copies
/// Temperature Sensor_A onto _B (the same run as the dialog's OK), `mv` moves room _B by +10 mm in X.
#[cfg(test)]
pub(crate) fn demo_csheet_room_ops(ws: &mut Workspace, copy: bool, mv: bool) {
    use crate::pcb::room_move;
    use crate::units::Nm;
    let Some(b) = ws
        .projects
        .iter_mut()
        .filter(|p| p.name == "CSheetDemo.PrjPcb")
        .flat_map(|p| p.docs.iter_mut())
        .find_map(|d| match &mut d.kind {
            DocKind::Pcb(b) if d.name == "CSheetDemo.PcbDoc" => Some(b),
            _ => None,
        })
    else {
        return;
    };
    if copy {
        if let Err(e) = room_move::copy_room_format(b, "Temperature Sensor_A", &["Temperature Sensor_B".to_string()], &Default::default()) {
            eprintln!("Copy Room Format: {e}");
        }
    }
    if mv {
        if let Some(ri) = b.rooms.iter().position(|r| r.name == "Temperature Sensor_B") {
            room_move::move_room(b, ri, [Nm::from_mm(10.0), Nm::ZERO]);
        }
    }
}

#[cfg(test)]
/// Update PCB for the component sheet demo: the diff of the netlist applied to CSheetDemo.PcbDoc, the new
/// footprints get uids, and the sheet rooms take their members.
fn csheet_eco(ws: &mut Workspace, pi: usize, lib: &crate::library::Library) {
    use crate::netlist::eco::{apply, diff, sync_room_members};
    ws.assign_uids();
    let netlist = crate::netlist::extract(&ws.projects[pi], lib);
    for d in ws.projects[pi].docs.iter_mut() {
        if let (DocKind::Pcb(b), "CSheetDemo.PcbDoc") = (&mut d.kind, d.name.as_str()) {
            let changes = diff(&netlist, b);
            apply(b, &changes, &netlist, lib);
        }
    }
    ws.assign_uids();
    for d in ws.projects[pi].docs.iter_mut() {
        if let (DocKind::Pcb(b), "CSheetDemo.PcbDoc") = (&mut d.kind, d.name.as_str()) {
            sync_room_members(b, &netlist);
        }
    }
}

#[cfg(test)]
mod title_bar_tests {
    #[test]
    fn project_options_button_needs_a_project() {
        let mut ws = crate::model::demo_workspace();
        assert!(super::workspace_has_project(&ws));
        ws.projects.clear();
        assert!(!super::workspace_has_project(&ws));
    }
}
