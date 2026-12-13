//! The Action list that menus, shortcuts and panels push, and the code that runs each one.

use super::*;

/// A choice in the Components panel's library drop-down.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LibChoice {
    /// A library of the library folder, by name.
    Library(String),
    /// The active project's library document.
    Project,
    KiCad,
}

pub(super) enum Action {
    New(NewKind),
    AddTo(usize, NewKind),
    /// Opens the New project dialog (`new_project.rs`).
    NewProject,
    /// Opens a general library item (kind, name) as a document, for editing (Preferences > Project Defaults).
    EditLibraryItem(crate::project::library_store::StoreKind, String),
    OpenDialog,
    OpenGroup(PathBuf),
    Save,
    SaveAsDialog,
    SaveCopyDialog,
    CloseActive,
    CloseAll,
    CloseOthers(u64),
    CloseProjectDocs(Option<usize>),
    /// The Project Library node of a project (Libs folder): a view opens its document; the document itself opens
    /// with a double-click; Update from General Library asks first; Copy All Used is Make Project Library.
    OpenProjectLib(usize, crate::model::LibView),
    OpenProjectLibDoc(usize),
    ProjectLibUpdate(usize),
    ProjectLibCopyAll(usize),
    Exit,
    Undo,
    Redo,
    /// Runs an output job document: the items at `only` (indices; empty = every enabled item).
    RunOutJob {
        doc: u64,
        only: Vec<usize>,
    },
    /// Adds a Draftsman Drawing output to the output job `doc` (linked to the project's first drawing).
    AddDraftsman {
        doc: u64,
    },
    /// Links output `item` of the output job `doc` to a new drawing document.
    NewDraftsman {
        doc: u64,
        item: usize,
    },
    Cut,
    Copy,
    CopyAsText,
    Paste,
    Delete,
    // Not in the menus (the Actions stay).
    BreakWire,
    Duplicate,
    Rotate,
    /// Edit > Origin > Set: the next click on the board sets the origin.
    SetOrigin,
    /// Edit > Origin > Reset: the origin goes back to the board corner.
    ResetOrigin,
    /// Edit > Jump > Component: centre on the selected component.
    JumpComponent,
    /// Edit > Jump > Net: highlight and zoom to the net of the selection.
    JumpNet,
    /// Edit > Jump > Location / Pad: the jump dialog.
    JumpDialog,
    Deselect,
    SelectAll,
    Find(bool),
    FindNext,
    FindPrev,
    IncrementPart,
    Fit(Fit),
    Zoom(f32),
    ZoomSelected,
    /// Components table of the PCB panel: lock (true) or unlock (false) these footprints (indices into the board).
    SetFootprintsLocked(Vec<usize>, bool),
    FullScreen,
    ToggleUnits,
    /// View > Grids command (schematic, board, library canvases).
    GridCmd(super::grids::GridCmd),
    /// View > Grids > Grid Manager (board).
    GridManager,
    ShowRight(RightTab),
    SplitWith(u64, bool),
    Unsplit,
    NewWindow(u64),
    /// A tab dropped outside its window: the document goes to a new window placed at the screen point, if known.
    DetachTab(u64, Option<egui::Pos2>),
    /// A tab dragged along its bar: moved before the tab with that id (`None`: to the end).
    MoveTab(u64, Option<u64>),
    Compile(Option<usize>),
    CrossProbeMsg(i32),
    RemoveActive,
    ProjectDocs,
    Variants(Option<usize>),
    ProjectOptions(Option<usize>),
    /// Project Options opened on the page of this name (`project_options2::PAGES`), e.g. the board bar's
    /// Room Options... on "Rooms". The old window (Classic) opens on its tab that holds the page's settings.
    ProjectOptionsPage(Option<usize>, &'static str),
    /// Explore: the system file manager shows this file or folder (`util::reveal_in_file_manager`).
    Reveal(PathBuf),
    Drc,
    /// Tools > Live DRC: the background check after edits, on or off (saved in Preferences).
    ToggleOnlineDrc,
    /// Tools > Reset Error Markers: the same as the DRC tab's Clear All.
    ResetErrorMarkers,
    BrowseViolations,
    /// A double click on a row of the DRC tab: the board opens and zooms onto that violation (`drc_tab.rs`).
    DrcGoTo(u64, crate::pcb::drc_view::DrcEntry),
    /// Delete / Backspace in the DRC tab: the picked rows and their markers go.
    DrcRemovePicked,
    /// The DRC tab's Clear All: every row and every marker go.
    DrcClearAll,
    Annotate,
    ResetDesignators,
    UpdatePcb,
    /// Design > Update Schematics.
    UpdateSchematics,
    /// Make Schematic Library (true) / Make PCB Library (false) into the project library.
    MakeLibrary(bool),
    /// Edit > Update From Libraries (false) / Update Selected From Libraries (true): opens the list.
    UpdateFromLibs(bool),
    /// The Library row's Update of a placed object: a confirmation first when the copy has local edits.
    LibUpdate {
        pi: usize,
        row: crate::project::libsync::LibRow,
    },
    /// Board component's Footprint combo: the footprint `uid` of board `id` takes the library footprint `name`.
    SwapFootprint {
        id: u64,
        uid: u64,
        name: String,
    },
    /// Board component's Type row: the schematic part linked to footprint `uid` of board `id` takes BOM type `ty`.
    SetFootprintBomType {
        id: u64,
        uid: u64,
        ty: crate::model::PartType,
    },
    /// The multi-footprint Properties: switch the footprint or set the BOM type of several footprints of board `id`.
    MultiFootprint {
        id: u64,
        req: crate::pcb::props_multi::FpRequest,
    },
    /// A warning about the board itself (several closed contours on Board Shape), listed in Messages.
    BoardWarning(String),
    /// An information line of the board editor (a canvas edit that stayed out because of locks): Messages.
    BoardNotice(String),
    /// Copy Room Format of a board room (`None`: the selected room); opens the dialog.
    CopyRoomFormat(Option<String>),
    /// Copy Room Format run: the source room and the target rooms of the same sheet.
    CopyRoomFormatRun {
        source: String,
        targets: Vec<String>,
        opts: crate::project::channels::CopyRoomOptions,
    },
    /// Update the placed objects (the confirmed row, or the ticked rows of the list).
    LibApply {
        pi: usize,
        placed: Vec<crate::project::libsync::Placed>,
    },
    CrossProbe,
    ShowParameters,
    /// Opens the sheet of note `index` (of document `id`), centres on it and selects it (the Notes tab of the Messages panel).
    ShowNote(u64, usize),
    PlacePartDialog,
    PlaceComponentDialog,
    /// Tools > Place Selected Components: the footprints of the selected components follow the cursor in turn.
    PlaceSelectedComponents,
    PlaceLib(usize),
    /// The Components panel's library choice (a library of the folder, the project's, or KiCad).
    LibChoose(LibChoice),
    BomExport,
    OpenBom,
    BoardInfo,
    /// Opens the Report window with this report (`dlg_report`).
    ShowReport(Box<dlg_report::Report>),
    MeasureTool,
    MeasureSelected,
    UnrouteAll,
    Unroute(pcb::Unroute),
    /// Route > Gloss Selected: the selected track's net, or all tracks (`true` = retrace instead).
    GlossSelected(bool),
    RepourAll,
    Rules,
    /// Design > Classes...: the Object Class Explorer of the active PCB.
    ClassExplorer,
    LayerStack,
    DefineBoard,
    ReportHierarchy,
    RunScript,
    View3d(bool),
    /// The view switcher of a document (None = the active one): 1 the assembly that holds the board
    /// (its tab), 2 the board in 2D, 3 in 3D (`switch_view`).
    SwitchView(Option<u64>, crate::pcb::view_switch::BoardView),
    FlipBoard,
    /// Shows the Properties pane (the board canvas's right-click menu).
    ShowPropertiesPane,
    About,
    Help(u8),
    Preferences,
    OpenDoc(u64),
    /// Opens a schematic and selects one object of it (Connected To double click).
    OpenSheetSelect {
        doc: u64,
        sel: crate::sheet::Sel,
    },
    /// Opens the class window of net class `class` of the project of document `doc` (a wire's or track's Classes).
    OpenNetClass {
        doc: u64,
        class: String,
    },
    CloseTab(u64),
    Rename(RenameTarget),
    RemoveDoc(u64),
    /// Moves document `.0` of its project next to document `.1`: after it when `.2`, else before it
    /// (Projects tree, drag of a source document).
    MoveDoc(u64, u64, bool),
    CloseProject(usize),
    SetTool(Tool),
    /// A component sheet was just drawn (its index): the Component Sheet window opens to link its document.
    PickComponentSheet(usize),
    /// The Component Sheet window's OK: the component sheet `.0` of the active sheet links the document `.1`.
    LinkComponentSheet(usize, String),
    /// The window's Cancel, or no document can be linked: the component sheet just drawn is taken away again.
    CancelComponentSheet,
    SetPcbTool(PcbTool),
    ClearMessages,
    FocusProject(usize),
    PreferencesAt(&'static str),
    ToggleSingleLayer,
    /// Title bar close button: asks first when other windows are open.
    CloseWindow,
    CloseWindowOnly(usize),
    LibCreate,
    LibEdit(usize),
    LibDuplicate(usize),
    LibDelete(usize),
    LibFromSelection,
    LibExport,
    /// File > Export Project (zip)...: the active project's folder as one zip archive (no backups).
    ExportProjectZip,
    /// Reloads the local library file (Refresh, F5).
    LibRefresh,
    /// Opens the path dialog of a KiCad import or export.
    KicadDialog(super::kicad_files::KicadOp),
    McpDialog,
    McpSet(bool),
    /// Design > Rule Wizard...: opens the five-step wizard for a new rule.
    RuleWizard,
    /// Tools > Teardrops...: opens the dialog; `Teardrops` applies its options.
    TeardropsDialog,
    Teardrops(dlg_teardrops::TeardropOpts),
    /// Schematic toolbar > Power > Customize...: opens the power port symbols (`dlg_power_symbols.rs`).
    PowerSymbolsDialog,
    /// Schematic toolbar > Directives > Customize...: the same window, opened on its Directives tab.
    DirectivesDialog,
    /// Saves the power port symbols and the directives (OK of that dialog): `PowerPorts.json`.
    PowerSymbolsSave(Vec<crate::model::SymbolDef>, Vec<String>, Vec<crate::model::SymbolDef>),
    /// Places the power port symbol of this name (a built-in, an edited built-in or a user symbol) with its default net.
    PlacePower(&'static str),
    /// Via Stitching/Shielding > Add Stitching to Net... and its apply step.
    StitchDialog,
    Stitch(dlg_stitching::StitchOpts),
    /// Edit Area... of the stitching dialog: draw the area on the board, then the dialog comes back.
    StitchEditArea(dlg_stitching::StitchOpts),
    /// The Edit Area drawing for the dialog ended (None = dropped).
    StitchAreaDrawn(Option<Vec<crate::units::Pt>>),
    /// The stitching dialog opened on the stitching area with this id (a double click on one of its vias).
    StitchEditDialog(u32),
    /// Via Stitching/Shielding > Add Shielding to Net... and its apply step (reconstructed).
    ShieldDialog,
    Shield(dlg_stitching::ShieldingOpts),
    /// Remove Via Stitching/Shielding Group. `None` picks the group: the selected via's, the only
    /// one, or from a chooser. `Some` is an index into the document's groups.
    RemoveViaGroup(dlg_stitching::GroupKind, Option<usize>),
    /// Tools > Equalize Net Lengths.
    EqualizeLengths,
    /// Edit > Align > (one of the eight operations): the selected footprints or parts.
    Align(crate::edit_ops::align::AlignOp),
    /// Edit > Slice Tracks: asks for the cut line, then cuts (`Dialog::SliceTracks`).
    SliceTracksDialog,
    /// Edit > Find Similar Objects (Shift+F): opens the "Find Similar" drop-down of the Properties.
    FindSimilarDialog,
    /// Replace Component: the schematic parts of `doc` (or, for a board, the parts linked to its footprints `designators`)
    /// take another library component, chosen in the Replace Component window. One undo step per document.
    ReplaceComponent {
        doc: u64,
        designators: Vec<String>,
    },
    /// Properties of a schematic part > Design Item ID > Choose...: the Components pane, searched for the symbol's name.
    ShowComponentsFor(String),
    /// Properties of a schematic part > Edit in Library: the component's editor (by its library name).
    EditComponentInLibrary(String),
    /// Edit > Selection Memory: store, recall or clear a slot (1 to 8); `None` clears every slot.
    SelMemStore(usize),
    SelMemRecall(usize),
    SelMemClear(Option<usize>),
    // --- ux-m-pcbbar ---
    /// Auto Route All...: opens its dialog (`Dialog::AutoRoute`).
    AutoRouteDialog,
    /// Auto Route All's OK: routes the open connections with these settings (one undo step).
    AutoRouteRun(dlg_autoroute::AutoRouteOpts),
    /// Auto Route Selected: the nets of the selection, default settings, no dialog.
    AutoRouteSelected,
    /// Route Bus...: opens its dialog (`Dialog::RouteBus`).
    RouteBusDialog,
    /// Route Bus's OK: routes the bus of these connections (one undo step).
    RouteBusRun(dlg_autoroute::BusOpts),
    /// Fanout Selected Components (false) or BGA Escape Selected Component (true), default options.
    FanoutSelected(bool),
    /// Clean Up Tracks: the track clean-up, then the loops of every net.
    CleanUpTracks,
    /// Un-Route All: asks first (`Dialog::ConfirmUnrouteAll`), then `UnrouteAll`.
    UnrouteAllConfirm,
    /// Via Groups... for the stitching (`GroupKind::Stitching`) or shielding groups: the list to remove one.
    ViaGroupsList(dlg_stitching::GroupKind),
    /// Create xSignals From Selected Components: the two selected components are the ends.
    CreateXSignalsSelected,
    // --- ux-m-menus ---
    /// File > Import: a board entry (DXF, SES, IDF) picks a file and imports it into the open board.
    BoardImport(import_menu::BoardImport),
    /// File > Export: an entry of the flat list writes its files to a folder picked.
    FileExport(export_menu::ExportItem),
    /// Edit > Paste Array...: the dialog for the selected components.
    PasteArrayDialog,
    /// Project > Add Existing to Project...: picks PCBCraft save files and adds their documents to the project (None = the active one).
    AddExisting(Option<usize>),
    // --- ux-gapsb ---
    /// Properties of a board component > Footprint > Edit in Footprint: the footprint's document in the library.
    EditFootprintInLibrary(String),
    // --- w9-d ---
    /// Edit > Move > Mirror X: the selection flips left-right about its centre.
    MirrorX,
    /// Edit > Move > Mirror Y: the selection flips top-bottom about its centre.
    MirrorY,
}

impl WorkbenchApp {
    /// Makes tab `id` closed: removed from the tabs, and the active one moves to a neighbour.
    pub(super) fn close_tab(&mut self, id: u64) {
        if let Some(i) = self.tabs.iter().position(|t| *t == id) {
            self.tabs.remove(i);
            if self.active == Some(id) {
                self.active = self.tabs.get(i.min(self.tabs.len().saturating_sub(1))).copied();
            }
        }
        if self.active.is_none() {
            self.focus = Focus::Left;
        }
    }

    pub(super) fn run(&mut self, action: Action, ctx: &egui::Context) {
        // Edit and View commands of a library document are key presses for its canvas (`edit_ui.rs`).
        if matches!(self.active_kind(), Some(DocKind::LibDoc(_))) {
            if let Some(cmd) = super::edit_ui::library_canvas_cmd_of(&action) {
                super::edit_ui::post_canvas_cmd(ctx, cmd);
                return;
            }
            if let Some(keys) = super::edit_ui::library_keys_of(&action) {
                super::edit_ui::post_menu_keys(ctx, keys);
                return;
            }
        }
        // Copy, Cut and Paste on a sheet template go to its canvas (the selection lives there).
        let clip_cmd = match action {
            Action::Copy => Some(super::view_template::ClipCmd::Copy),
            Action::Cut => Some(super::view_template::ClipCmd::Cut),
            Action::Paste => Some(super::view_template::ClipCmd::Paste),
            _ => None,
        };
        if let (Some(cmd), Some(id)) = (clip_cmd, self.active) {
            if matches!(self.active_kind(), Some(DocKind::SheetTemplate(_))) {
                if !matches!(cmd, super::view_template::ClipCmd::Paste) {
                    super::edit_ui::mark_system_clipboard(ctx, None);
                }
                super::view_template::menu_clip(ctx, id, cmd);
                return;
            }
        }
        let is_pcb = self.kind_tag() == 2;
        match action {
            Action::New(k) => {
                let pi = self.active_project();
                self.add_doc(pi, k);
            }
            Action::AddTo(pi, k) => {
                if pi < self.ws.projects.len() {
                    self.add_doc(pi, k);
                }
            }
            Action::NewProject => self.open_start_page(true),
            Action::EditLibraryItem(kind, name) => self.edit_library_item(kind, &name),
            Action::OpenDialog => self.open_start_page(false),
            Action::OpenGroup(p) => {
                self.open_from(p);
            }
            // Save on a library document writes it back into the library, not the project file
            Action::Save if self.active_is_library_item() => self.save_active_library_item(),
            Action::Save => match self.ws_path.clone() {
                Some(p) => self.save_to(p, false),
                None => self.run(Action::SaveAsDialog, ctx),
            },
            Action::SaveAsDialog | Action::SaveCopyDialog => {
                let copy = matches!(action, Action::SaveCopyDialog);
                let path = self.ws_path.clone().unwrap_or_else(|| self.default_save_path());
                let path = if copy {
                    path.with_file_name(format!("{} - Copy.DsnWrk", stem(&path.file_name().unwrap_or_default().to_string_lossy())))
                } else {
                    path
                };
                self.dialog = Some(Dialog::Save {
                    path: path.display().to_string(),
                    copy,
                });
            }
            Action::CloseActive => {
                if let Some(id) = self.active {
                    self.run(Action::CloseTab(id), ctx);
                }
            }
            Action::CloseAll => {
                self.tabs.clear();
                self.active = None;
                self.focus = Focus::Left;
            }
            Action::CloseOthers(id) => {
                self.tabs.retain(|t| *t == id);
                self.active = Some(id);
            }
            Action::CloseProjectDocs(pi) => {
                let pi = pi.unwrap_or_else(|| self.active_project());
                if let Some(p) = self.ws.projects.get(pi) {
                    let ids: Vec<u64> = p.docs.iter().map(|d| d.id).collect();
                    for id in ids {
                        self.run(Action::CloseTab(id), ctx);
                    }
                }
            }
            Action::Exit => self.quit(ctx),
            Action::Undo => self.history_step(ctx, false),
            Action::Redo => self.history_step(ctx, true),
            Action::RunOutJob { doc, only } => self.run_outjob_action(doc, only),
            Action::AddDraftsman { doc } => self.add_draftsman_item(doc),
            Action::NewDraftsman { doc, item } => self.new_draftsman_for_item(doc, item),
            Action::Copy => {
                if self.copy_selection() {
                    super::edit_ui::mark_system_clipboard(ctx, self.selection_text());
                }
            }
            Action::Cut => {
                // A cut moves what it copied, connected multi-part parts included (their refusal is for Delete only).
                if self.copy_selection() {
                    super::edit_ui::mark_system_clipboard(ctx, self.selection_text());
                    self.clip_cut = true;
                    if is_pcb {
                        self.with_pcb(pcb::delete_selected)
                    } else {
                        self.with_sheet(sheet::delete_selected)
                    }
                }
            }
            Action::CopyAsText => {
                if let Some(t) = self.selection_text() {
                    ctx.copy_text(t);
                    self.status = "Copied as text".into();
                }
            }
            Action::Paste => self.paste(),
            Action::Delete => {
                if is_pcb {
                    self.with_pcb(pcb::delete_selected);
                } else if let Some(msg) = self.sheet_delete_refusal() {
                    self.status = msg;
                } else {
                    self.with_sheet(sheet::delete_selected);
                }
            }
            Action::BreakWire => {
                if !is_pcb {
                    self.with_sheet(crate::sheet::wire_edit::break_selected);
                }
            }
            Action::Duplicate => {
                if is_pcb {
                    self.with_pcb(pcb::duplicate_selected)
                } else {
                    self.with_sheet(sheet::duplicate_selected)
                }
            }
            Action::Rotate => {
                if is_pcb {
                    self.with_pcb(|p, st| pcb::ref_pick::begin(p, st, pcb::ref_pick::RefOp::Rotate))
                } else {
                    self.with_sheet(sheet::rotate_selected)
                }
            }
            Action::Align(op) => self.align_selected(op),
            Action::SliceTracksDialog => self.dialog = Some(Dialog::SliceTracks { pts: Default::default() }),
            Action::FindSimilarDialog => self.similar_focus = true,
            Action::ReplaceComponent { doc, designators } => self.open_replace_component(doc, designators),
            Action::ShowComponentsFor(symbol) => {
                self.show_pane(Pane::Components);
                self.lib_symbol = Some(symbol);
            }
            Action::EditComponentInLibrary(name) => match self.lib.find(&name) {
                Some(i) => {
                    let c = self.lib.items[i].clone();
                    self.open_local_editor(Some(i), c);
                }
                None => self.status = format!("{name} is not in the component library"),
            },
            Action::SelMemStore(slot) => self.selection_store(slot),
            Action::SelMemRecall(slot) => self.selection_recall(slot),
            Action::SelMemClear(slot) => self.selection_clear(slot),
            Action::SetOrigin => self.with_pcb(|_, st| {
                pcb::origin::begin_set(st);
                false
            }),
            Action::ResetOrigin => self.with_pcb(pcb::origin::reset_undoable),
            Action::JumpComponent => self.with_pcb(|p, st| {
                if let PcbSel::Fp(i) = st.sel {
                    if i < p.footprints.len() {
                        pcb::origin::jump_footprint(st, p, i);
                    }
                }
                false
            }),
            Action::JumpDialog => self.open_jump_dialog(),
            Action::UpdateSchematics => self.update_schematics_menu(),
            Action::MakeLibrary(schematic) => self.make_library_menu(schematic),
            Action::JumpNet => {
                let mut res: Result<(), String> = Err("Select a component, track or via on a net first".into());
                self.with_pcb(|p, st| {
                    res = pcb::origin::jump_selection_net(st, p).map(|_| ());
                    false
                });
                if let Err(e) = res {
                    self.status = e;
                }
            }
            Action::Deselect => {
                self.with_sheet(|_, st| {
                    st.sel = Sel::None;
                    false
                });
                self.with_pcb(|_, st| {
                    st.sel = PcbSel::None;
                    false
                });
            }
            Action::SelectAll => {
                self.with_sheet(|s, st| {
                    sheet::selection::select_all(s, st);
                    false
                });
                self.with_pcb(|p, st| {
                    pcb::selection::select_all(p, st);
                    false
                });
            }
            Action::Find(replace) => self.find_open(replace),
            Action::FindNext => self.find_step(true),
            Action::FindPrev => self.find_step(false),
            Action::IncrementPart => self.with_sheet(sheet::increment_part_number),
            Action::Fit(f) => {
                self.with_sheet(|_, st| {
                    st.fit = f;
                    false
                });
                self.with_pcb(|_, st| {
                    st.fit = f;
                    false
                });
            }
            Action::Zoom(z) => {
                self.with_sheet(|_, st| {
                    sheet::zoom_by(st, z, None);
                    false
                });
                self.with_pcb(|_, st| {
                    pcb::zoom_by(st, z, None);
                    false
                });
            }
            Action::SetFootprintsLocked(ids, on) => self.with_pcb(|p, st| {
                let before = p.clone();
                let mut n = 0;
                for i in ids {
                    if let Some(f) = p.footprints.get_mut(i) {
                        if f.locked != on {
                            f.locked = on;
                            n += 1;
                        }
                    }
                }
                if n > 0 {
                    pcb::push_undo(&before, st);
                }
                n > 0
            }),
            Action::ZoomSelected => {
                self.with_sheet(|s, st| {
                    sheet::zoom_selected(s, st);
                    false
                });
                self.with_pcb(|p, st| {
                    pcb::zoom_selected(p, st);
                    false
                });
            }
            Action::FullScreen => {
                let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
            }
            Action::ToggleUnits => {
                // The unit belongs to the active document: a schematic has its own (inches or mm), a board mm or mils.
                if matches!(self.active_kind(), Some(DocKind::Sheet(_))) {
                    self.sheet_inch = !self.sheet_inch;
                    self.status = if self.sheet_inch { "Units: inches".into() } else { "Units: mm".into() };
                } else {
                    self.units_mm = !self.units_mm;
                    self.status = if self.units_mm { "Units: mm".into() } else { "Units: mils".into() };
                }
            }
            Action::GridCmd(c) => self.grid_cmd(ctx, c),
            Action::GridManager => self.show_grid_manager(ctx),
            Action::ShowRight(t) => self.show_pane(t),
            Action::SplitWith(id, side_by_side) => self.split_with(id, side_by_side),
            Action::Unsplit => self.split = None,
            Action::NewWindow(id) => self.new_window(id),
            Action::DetachTab(id, at) => self.new_window_at(id, at),
            Action::MoveTab(id, before) => panels::move_tab_before(&mut self.tabs, id, before),
            Action::Compile(pi) => {
                let pi = pi.unwrap_or_else(|| self.active_project());
                self.compile(pi);
            }
            Action::CrossProbeMsg(dir) => {
                let with_doc: Vec<usize> = (0..self.messages.len()).filter(|i| self.messages[*i].doc_id.is_some()).collect();
                if with_doc.is_empty() {
                    self.status = "No messages to step through".into();
                    return;
                }
                let pos = with_doc.iter().position(|i| *i == self.msg_cursor);
                let next = match (pos, dir > 0) {
                    (Some(p), true) => (p + 1) % with_doc.len(),
                    (Some(p), false) => (p + with_doc.len() - 1) % with_doc.len(),
                    (None, _) => 0,
                };
                self.msg_cursor = with_doc[next];
                let m = &self.messages[self.msg_cursor];
                let (id, text) = (m.doc_id.unwrap(), m.text.clone());
                self.open_doc(id);
                self.status = text;
            }
            Action::RemoveActive => {
                if let Some(id) = self.active {
                    self.run(Action::RemoveDoc(id), ctx);
                }
            }
            Action::OpenProjectLib(pi, view) => {
                self.open_project_lib_view(pi, view);
            }
            Action::OpenProjectLibDoc(pi) => {
                let id = crate::project::projlib_ops::ensure_doc(&mut self.ws, pi);
                self.open_doc(id);
            }
            Action::ProjectLibUpdate(pi) => {
                let n = crate::project::projlib_ops::update_count(crate::project::lookup::project_library(&self.ws.projects[pi]), &self.lib);
                if n == 0 {
                    self.status = format!("Nothing to update: the project library has no copies of entries in {}", self.lib.name());
                } else {
                    self.dialog = Some(Dialog::UpdateProjectLib { pi, count: n });
                }
            }
            Action::ProjectLibCopyAll(pi) => {
                let doc = crate::project::projlib_ops::ensure_doc(&mut self.ws, pi);
                let hist = self.projlib_hist.entry(doc).or_default();
                match crate::project::projlib_ops::make(&mut self.ws, pi, &self.lib, hist) {
                    Ok((_, c)) => {
                        self.state(doc).modified = true;
                        self.status = format!(
                            "Project library: added {} components, {} symbols, {} footprints, {} templates ({} already there)",
                            c.components, c.symbols, c.footprints, c.part_types, c.kept
                        );
                        self.localize_projlib_models(pi);
                    }
                    Err(e) => self.status = e,
                }
            }
            Action::ProjectDocs => {
                let pi = self.active_project();
                self.dialog = Some(Dialog::ProjectDocs { pi });
            }
            Action::Variants(pi) => {
                let pi = pi.unwrap_or_else(|| self.active_project());
                self.dialog = Some(Dialog::Variants { pi, new_name: String::new() });
            }
            Action::ProjectOptions(pi) => self.open_project_options_on(pi, "General"),
            Action::ProjectOptionsPage(pi, page) => self.open_project_options_on(pi, page),
            Action::Reveal(path) => {
                if let Err(e) = crate::util::reveal_in_file_manager(&path) {
                    self.status = e;
                }
            }
            Action::Drc => self.drc(),
            Action::ToggleOnlineDrc => {
                self.prefs.online_drc = !self.prefs.online_drc;
                self.prefs.save();
                let on = self.prefs.online_drc;
                for st in self.states.values_mut() {
                    st.pcb.online_drc = on;
                }
                self.status = if on {
                    "Live DRC on".into()
                } else {
                    "Live DRC off: run Design Rule Check to check the board".into()
                };
            }
            Action::ResetErrorMarkers => self.drc_clear_all(),
            Action::DrcClearAll => self.drc_clear_shown(),
            Action::BrowseViolations => self.browse_violations(true),
            Action::DrcGoTo(id, entry) => self.drc_go_to(id, entry),
            Action::DrcRemovePicked => self.drc_remove_picked(),
            Action::Annotate => self.annotate(false),
            Action::ResetDesignators => self.annotate(true),
            Action::UpdatePcb => self.update_pcb(),
            Action::UpdateFromLibs(only) => self.open_update_libs(only),
            Action::LibUpdate { pi, row } => {
                if row.state == crate::project::libsync::SyncState::LocalEdits {
                    self.dialog = Some(Dialog::LibConfirm {
                        pi,
                        name: row.name,
                        placed: row.placed,
                    });
                } else {
                    self.libsync_run(pi, &row.placed);
                }
            }
            Action::LibApply { pi, placed } => self.libsync_run(pi, &placed),
            Action::SwapFootprint { id, uid, name } => self.swap_footprint(id, uid, &name),
            Action::SetFootprintBomType { id, uid, ty } => self.set_footprint_bom_type(id, uid, ty),
            Action::MultiFootprint { id, req } => self.run_multi_fp_request(id, req),
            Action::CopyRoomFormat(name) => self.open_copy_room_format(name),
            Action::CopyRoomFormatRun { source, targets, opts } => self.run_copy_room_format(source, targets, opts),
            Action::BoardNotice(text) => {
                let id = self.active;
                let doc = id.and_then(|i| find_doc(&self.ws, i)).map(|d| d.name.clone()).unwrap_or_default();
                self.add_message(MsgClass::Info, &doc, "PCB", text, id);
            }
            Action::BoardWarning(text) => {
                let id = self.active;
                let doc = id.and_then(|i| find_doc(&self.ws, i)).map(|d| d.name.clone()).unwrap_or_default();
                self.add_message(MsgClass::Warning, &doc, "Board Shape", text, id);
            }
            Action::CrossProbe => self.cross_probe(),
            Action::ShowParameters => self.show_pane(Pane::Parameters),
            Action::ShowNote(id, i) => self.show_note(id, i),
            Action::PlacePartDialog => self.dialog = Some(Dialog::PlacePart),
            Action::PlaceComponentDialog => self.dialog = Some(Dialog::PlaceComponent),
            Action::PlaceSelectedComponents => self.place_selected_components(),
            Action::PlaceLib(i) => {
                let Some(lc) = self.placeable_components().into_iter().nth(i) else { return };
                // A general component is copied into the active project's library (with its symbol and footprints).
                if let Some(pi) = self
                    .active
                    .and_then(|id| self.ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == id)))
                {
                    let in_project = self
                        .active_plib()
                        .is_some_and(|p| p.components.iter().any(|c| c.name.eq_ignore_ascii_case(&lc.name)));
                    if !in_project {
                        let doc = crate::project::projlib_ops::ensure_doc(&mut self.ws, pi);
                        let hist = self.projlib_hist.entry(doc).or_default();
                        match crate::project::projlib_ops::adopt_component(&mut self.ws, pi, &self.lib, hist, &lc.name) {
                            Ok(true) => {
                                self.state(doc).modified = true;
                                self.localize_projlib_models(pi);
                            }
                            Ok(false) => {}
                            Err(e) => self.status = e,
                        }
                    }
                }
                // Project library first, then the general library.
                let plib = self.active_plib().cloned();
                match self.kind_tag() {
                    1 => match lc.symbol.as_deref() {
                        None => self.status = format!("{} has no schematic symbol; place it on the PCB", lc.name),
                        Some(sym) => {
                            // The tool keeps its name as a static string: a built-in name, or one leaked once for a project symbol.
                            let name = SYMBOL_NAMES
                                .into_iter()
                                .find(|n| *n == sym)
                                .unwrap_or_else(|| crate::project::projlib_ops::static_name(sym));
                            match (Some(name), crate::project::lookup::symbol_in(plib.as_ref(), Some(&self.lib), sym)) {
                                (Some(name), Some(def)) => {
                                    let comp = sheet::PlaceComp {
                                        name: lc.name.clone(),
                                        params: lc.params.clone(),
                                        symbol: def,
                                    };
                                    self.with_sheet(|_, st| {
                                        st.set_tool(Tool::Place(name));
                                        st.place_value = Some(lc.value.clone());
                                        st.place_comp = Some(comp);
                                        false
                                    });
                                }
                                _ => self.status = format!("{sym} can't be placed from the library yet"),
                            }
                        }
                    },
                    2 => {
                        let fp = lc.footprints.first().and_then(|f| {
                            let def = crate::project::lookup::footprint_in(plib.as_ref(), Some(&self.lib), f)?;
                            let name = FOOTPRINT_NAMES
                                .into_iter()
                                .find(|n| n == f)
                                .unwrap_or_else(|| crate::project::projlib_ops::static_name(f));
                            Some((name, def))
                        });
                        match fp {
                            Some((name, def)) => {
                                let comp = pcb::PlaceComp {
                                    name: lc.name.clone(),
                                    footprint: def,
                                };
                                self.with_pcb(|_, st| {
                                    st.set_tool(PcbTool::Place(name));
                                    st.place_value = Some(lc.value.clone());
                                    st.place_comp = Some(comp);
                                    false
                                });
                            }
                            None => self.status = format!("{} has no footprint that can be placed", lc.name),
                        }
                    }
                    _ => self.status = "Open a schematic or PCB to place components".into(),
                }
            }
            Action::FocusProject(pi) => {
                if pi < self.ws.projects.len() {
                    self.show_pane(Pane::Projects);
                    self.expanded.insert(format!("p{pi}"));
                    self.expanded.insert(format!("p{pi}/src"));
                    self.tree_sel = Some(format!("p{pi}"));
                }
            }
            Action::LibCreate => {
                let mut draft = LibComponent::blank();
                draft.name = self.lib.unique_name("NEW_COMPONENT");
                self.open_local_editor(None, draft);
            }
            Action::LibEdit(i) => {
                if let Some(c) = self.lib.items.get(i).cloned() {
                    self.open_local_editor(Some(i), c);
                }
            }
            Action::LibDuplicate(i) => {
                if let Some(mut c) = self.lib.items.get(i).cloned() {
                    c.name = self.lib.unique_name(&format!("{}_COPY", c.name));
                    self.open_local_editor(None, c);
                }
            }
            Action::LibChoose(choice) => match choice {
                LibChoice::Library(name) => self.choose_library(&name),
                LibChoice::Project => {
                    self.lib_project = true;
                    self.kicad.active = false;
                    self.lib_sel = 0;
                }
                LibChoice::KiCad => self.kicad.active = true,
            },
            Action::LibRefresh => match crate::library::Library::open(self.lib.dir.clone(), self.lib.persist) {
                lib if lib.last_error.is_none() => {
                    self.lib = lib;
                    self.lib_sel = 0;
                    self.status = "Component library reloaded".into();
                }
                lib => self.status = lib.last_error.unwrap_or_default(),
            },
            Action::LibDelete(i) => {
                if i < self.lib.items.len() {
                    self.dialog = Some(Dialog::LibDelete { at: i });
                }
            }
            Action::LibFromSelection => self.lib_from_selection(),
            Action::LibExport => {
                let path = PathBuf::from(&self.prefs.workspace_dir).join("Exports").join("Component Library.json");
                match self.lib.export_to(&path) {
                    Ok(()) => self.info("Library", format!("Exported {} components to {}", self.lib.items.len(), path.display())),
                    Err(e) => self.add_message(MsgClass::Error, "Components", "Library", format!("Export failed: {e}"), None),
                }
                self.show_messages();
            }
            Action::ExportProjectZip => self.export_project_zip(),
            Action::McpDialog => self.dialog = Some(Dialog::Mcp),
            Action::PreferencesAt(page) => {
                let group = page.split('/').next().unwrap_or("System");
                self.open_preferences(page, &[group]);
            }
            Action::ToggleSingleLayer => self.with_pcb(|_, st| {
                st.single_layer = !st.single_layer;
                false
            }),
            Action::CloseWindow => {
                if self.windows.is_empty() {
                    self.quit(ctx);
                } else {
                    self.dialog = Some(Dialog::CloseAsk { win: self.cur_win });
                }
            }
            Action::CloseWindowOnly(w) => self.close_window_req = Some(w),
            Action::McpSet(on) => {
                if on {
                    self.mcp_start(ctx);
                } else {
                    self.mcp_stop();
                }
                self.prefs.mcp_enabled = on;
                if self.shot_path.is_none() {
                    self.prefs.save();
                }
            }
            Action::KicadDialog(op) => self.kicad_dialog(op),
            Action::BomExport => self.bom_export(),
            Action::OpenBom => self.open_bom(),
            Action::BoardInfo => {
                let lines =
                    self.active
                        .and_then(|id| find_doc(&self.ws, id))
                        .and_then(|d| if let DocKind::Pcb(p) = &d.kind { Some(pcb::board_info(p)) } else { None });
                let mut rep = dlg_report::Report::new("Board Information", &["Item", "Value"]);
                for l in lines.unwrap_or_default() {
                    let (k, v) = l.split_once(": ").unwrap_or((l.as_str(), ""));
                    rep.row(vec![k.to_string(), v.to_string()]);
                }
                self.dialog = Some(Dialog::Report { rep: Box::new(rep), sel: None });
            }
            Action::ShowReport(rep) => self.dialog = Some(Dialog::Report { rep, sel: None }),
            Action::MeasureTool => {
                self.with_sheet(|_, st| {
                    st.set_tool(Tool::Measure);
                    false
                });
                self.with_pcb(|_, st| {
                    st.set_tool(PcbTool::Measure);
                    false
                });
            }
            Action::MeasureSelected => match self.selection_text() {
                Some(t) => {
                    self.info("Measure", t);
                    self.show_messages();
                }
                None => self.status = "Select an object to measure".into(),
            },
            Action::UnrouteAll => self.with_pcb(pcb::unroute_all),
            Action::Unroute(what) => self.with_pcb(|p, st| pcb::unroute_selection(p, st, what)),
            Action::GlossSelected(retrace) => self.gloss_selected(retrace),
            Action::RepourAll => self.with_pcb(pcb::repour_all),
            Action::ShowPropertiesPane => self.show_pane(Pane::Properties),
            Action::TeardropsDialog => self.open_teardrops_dialog(),
            Action::Teardrops(o) => self.apply_teardrops(&o),
            Action::PowerSymbolsDialog => self.open_power_symbols_dialog(),
            Action::DirectivesDialog => self.open_directives_dialog(),
            Action::PowerSymbolsSave(draft, hidden, dirs) => self.save_power_symbols(draft, hidden, dirs),
            Action::PlacePower(name) => self.place_power(name),
            Action::StitchDialog => self.open_stitch_dialog(),
            Action::Stitch(o) => self.apply_stitch(&o),
            Action::StitchEditArea(o) => self.stitch_edit_area(o),
            Action::StitchAreaDrawn(r) => self.stitch_area_drawn(r),
            Action::StitchEditDialog(id) => self.open_stitch_edit(id),
            Action::ShieldDialog => self.open_shield_dialog(),
            Action::Shield(o) => self.apply_shield(&o),
            Action::RemoveViaGroup(kind, pick) => self.remove_via_group(kind, pick),
            Action::EqualizeLengths => self.equalize_net_lengths(),
            Action::Rules => self.open_rules_editor(),
            Action::RuleWizard => self.open_rule_wizard(),
            Action::ClassExplorer => {
                if self.prefs.classic_project_options {
                    if is_pcb {
                        self.open_class_explorer();
                    }
                } else {
                    // The new window on its Classes page, starting with the active board.
                    let pi = self.active_project();
                    let board = self
                        .active
                        .filter(|id| matches!(find_doc(&self.ws, *id).map(|d| &d.kind), Some(DocKind::Pcb(_))))
                        .unwrap_or(0);
                    self.open_project_options2(pi, project_options2::PAGE_CLASSES, board);
                }
            }
            Action::LayerStack => {
                if let Some(Document { kind: DocKind::Pcb(p), .. }) = self.active.and_then(|id| find_doc(&self.ws, id)) {
                    self.dialog = Some(Dialog::LayerStack {
                        draft: p.stackup.clone(),
                        sel: None,
                        note: String::new(),
                    });
                }
            }
            Action::DefineBoard => {
                self.show_pane(Pane::Properties);
                self.with_pcb(|_, st| {
                    st.sel = PcbSel::None;
                    false
                });
                self.status = "Edit the board size under Properties > Board Information".into();
            }
            Action::ReportHierarchy => {
                let pi = self.active_project();
                let p = &self.ws.projects[pi];
                let mut rep = dlg_report::Report::new(&format!("Hierarchy of {}", p.name), &["Document"]);
                for d in &p.docs {
                    rep.row(vec![doc_label(p, d)]);
                }
                self.run(Action::ShowReport(Box::new(rep)), ctx);
            }
            Action::RunScript => self.run_script(),
            // 2 and 3 (keys and menu) go through the view switcher: from the assembly tab of view 1 they
            // go back to the board (a plain `view3d` flag left view 1 on, so 3 did nothing there).
            Action::View3d(on) => {
                let v = if on {
                    crate::pcb::view_switch::BoardView::ThreeD
                } else {
                    crate::pcb::view_switch::BoardView::TwoD
                };
                self.run(Action::SwitchView(None, v), ctx);
            }
            Action::SwitchView(doc, v) => {
                if let Some(id) = doc.or(self.active) {
                    self.switch_view(id, v);
                }
            }
            Action::FlipBoard => self.with_pcb(|_, st| {
                // In the GL 3D view the board is turned over by the camera (the other side of the board).
                if st.view3d && crate::view3d::gl_available() {
                    st.cam3d.flip_side();
                    return false;
                }
                st.flip = !st.flip;
                st.fit = Fit::Paper;
                false
            }),
            Action::About => self.dialog = Some(Dialog::About),
            Action::Help(n) => self.dialog = Some(Dialog::Help(n)),
            Action::Preferences => self.open_preferences("System/General", &[]),
            Action::OpenDoc(id) => self.open_doc(id),
            Action::OpenNetClass { doc, class } => self.open_net_class(doc, &class),
            Action::OpenSheetSelect { doc, sel } => {
                self.open_doc(doc);
                if let Some(ds) = self.states.get_mut(&doc) {
                    crate::sheet::selection::store(&mut ds.sheet, vec![sel], sel);
                }
            }
            Action::CloseTab(id) => {
                // a changed library item asks Save / Discard / Cancel first (library_edit_bar)
                if !self.library_close_waits(ctx, id) {
                    self.close_tab(id);
                }
            }
            Action::Rename(target) => {
                let text = match target {
                    RenameTarget::Project(pi) => self.ws.projects.get(pi).map(|p| p.name.clone()),
                    RenameTarget::Doc(id) => find_doc(&self.ws, id).map(|d| d.name.clone()),
                };
                if let Some(text) = text {
                    self.dialog = Some(Dialog::Rename { target, text });
                }
            }
            Action::RemoveDoc(id) => {
                for p in &mut self.ws.projects {
                    p.docs.retain(|d| d.id != id);
                }
                self.run(Action::CloseTab(id), ctx);
                self.states.remove(&id);
                self.recent_docs.retain(|d| *d != id);
            }
            Action::MoveDoc(id, target, after) => {
                let before = super::undo::tree_snap(&self.ws);
                for p in &mut self.ws.projects {
                    if super::panels::move_doc(&mut p.docs, id, target, after) {
                        self.status = "Document order changed".into();
                    }
                }
                self.tree_record(before);
            }
            Action::CloseProject(pi) => {
                if pi < self.ws.projects.len() {
                    let ids: Vec<u64> = self.ws.projects[pi].docs.iter().map(|d| d.id).collect();
                    for id in ids {
                        self.run(Action::CloseTab(id), ctx);
                        self.states.remove(&id);
                        self.recent_docs.retain(|d| *d != id);
                    }
                    self.ws.projects.remove(pi);
                    self.expanded.clear();
                }
            }
            Action::SetTool(t) => self.with_sheet(|_, st| {
                st.set_tool(t);
                false
            }),
            Action::PickComponentSheet(sym) => self.pick_component_sheet(sym),
            Action::LinkComponentSheet(sym, doc) => self.link_component_sheet(sym, doc),
            Action::CancelComponentSheet => self.cancel_component_sheet(),
            Action::SetPcbTool(t) => self.with_pcb(|_, st| {
                st.set_tool(t);
                false
            }),
            Action::ClearMessages => self.messages.clear(),
            // --- ux-m-pcbbar ---
            Action::AutoRouteDialog => self.open_autoroute_dialog(),
            Action::AutoRouteRun(o) => self.run_autoroute(vec![], o),
            Action::AutoRouteSelected => self.autoroute_selected(),
            Action::RouteBusDialog => self.open_bus_dialog(),
            Action::RouteBusRun(o) => self.run_route_bus(&o),
            Action::FanoutSelected(bga) => self.fanout_selected(bga),
            Action::CleanUpTracks => self.clean_up_tracks(),
            Action::UnrouteAllConfirm => self.open_unroute_all_confirm(),
            Action::ViaGroupsList(kind) => self.open_via_groups_list(kind),
            Action::CreateXSignalsSelected => self.create_xsignals_selected(),
            // --- ux-m-menus ---
            Action::BoardImport(kind) => self.board_import(kind),
            Action::FileExport(item) => self.file_export(item),
            Action::PasteArrayDialog => self.open_paste_array(),
            Action::AddExisting(pi) => self.add_existing(pi),
            // --- ux-gapsb ---
            Action::EditFootprintInLibrary(name) => {
                let library = self.libs.active.clone();
                if self.lib.footprint(&name).is_some() {
                    self.open_lib_footprint(&library, &name);
                } else {
                    self.status = format!("{name} is not in the component library");
                }
            }
            // --- w9-d ---
            // The board's Mirror and Rotate menu entries start the same reference-point pick as the keys.
            Action::MirrorX => {
                if is_pcb {
                    self.with_pcb(|p, st| pcb::ref_pick::begin(p, st, pcb::ref_pick::RefOp::MirrorX))
                } else {
                    self.with_sheet(|sh, st| sheet::mirror_selected(sh, st, MirrorAxis::X))
                }
            }
            Action::MirrorY => {
                if is_pcb {
                    self.with_pcb(|p, st| pcb::ref_pick::begin(p, st, pcb::ref_pick::RefOp::MirrorY))
                } else {
                    self.with_sheet(|sh, st| sheet::mirror_selected(sh, st, MirrorAxis::Y))
                }
            }
        }
    }

    /// Component Sheet window: the documents the block just drawn may link (no cycles, not this sheet). With none,
    /// the block is taken away again.
    fn pick_component_sheet(&mut self, sym: usize) {
        let Some(id) = self.active else { return };
        let Some(name) = find_doc(&self.ws, id).map(|d| d.name.clone()) else { return };
        let docs = crate::project::lookup::project_of_doc(&self.ws, id)
            .map(|p| crate::sheet::sheet_links::project_sheets(&p.docs))
            .unwrap_or_default();
        let choices = crate::sheet::sheet_links::eligible_children(&docs, &name);
        if choices.is_empty() {
            self.status = "No other schematic sheet can be linked here: a link would close a cycle, or the project has no other schematic".into();
            self.cancel_component_sheet();
            return;
        }
        self.dialog = Some(Dialog::PickSheetChild {
            choices,
            pick: 0,
            sym,
            filter: String::new(),
        });
    }

    /// OK in the Component Sheet window: the block links the document `name`. The block's entries and its name follow
    /// the document at the next link sync. Part of the undo step of the placement (no step of its own).
    fn link_component_sheet(&mut self, sym: usize, name: String) {
        let Some(target) = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.name == name && matches!(d.kind, DocKind::Sheet(_)))
            .map(|d| d.id)
        else {
            return;
        };
        // The creation order over the project's component sheets: the letters of a repeated sheet follow it.
        let order = self
            .ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .filter_map(|d| match &d.kind {
                DocKind::Sheet(s) => s.sheet_symbols.iter().map(|x| x.link.order).max(),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            + 1;
        self.with_sheet(|s, _| {
            let Some(ss) = s.sheet_symbols.get_mut(sym) else { return false };
            ss.child = name;
            ss.link.doc = target;
            ss.link.order = order;
            ss.link.missing = false;
            true
        });
        self.uids_dirty = true;
    }

    /// Cancel in the Component Sheet window: the state before the placement (its undo step) comes back.
    fn cancel_component_sheet(&mut self) {
        self.with_sheet(|s, st| {
            if let Some(prev) = st.undo.pop() {
                *s = prev;
                st.redo.clear();
            }
            true
        });
        self.uids_dirty = true;
    }

    /// Links and entries of every component sheet of every project follow the documents they link (`sheet_links::
    /// sync_project`). Runs when edits set `uids_dirty` and on load; the notes go to Messages.
    pub(super) fn sync_links(&mut self) {
        let mut notes = vec![];
        for p in self.ws.projects.iter_mut() {
            notes.extend(crate::sheet::sheet_links::sync_project(&mut p.docs));
        }
        for (warn, text) in notes {
            let class = if warn { MsgClass::Warning } else { MsgClass::Info };
            self.add_message(class, "", "Component Sheet", text, None);
        }
    }

    /// The key set for a command (the person's choice, or the original's default).
    pub(super) fn key_of(&self, id: &str) -> String {
        match self.prefs.keys.get(id) {
            Some(k) => k.clone(),
            None => keys::find(id).map(|c| c.default.to_string()).unwrap_or_default(),
        }
    }

    /// What a shortcut does.
    pub(super) fn cmd_action(&self, id: &str) -> Option<Action> {
        let kind = self.kind_tag();
        Some(match id {
            "file.new_sch" => Action::New(NewKind::Sheet),
            "file.new_pcb" => Action::New(NewKind::Pcb),
            "file.new_project" => Action::NewProject,
            "file.new_component" => Action::LibCreate,
            "file.open" => Action::OpenDialog,
            "file.close" => Action::CloseActive,
            "file.save" => Action::Save,
            "file.save_as" => Action::SaveAsDialog,
            "file.save_copy" => Action::SaveCopyDialog,
            "file.run_script" => Action::RunScript,
            "file.exit" => Action::Exit,
            "edit.undo" => Action::Undo,
            "edit.redo" => Action::Redo,
            "edit.redo_shift" => Action::Redo,
            "edit.copy_text" => Action::CopyAsText,
            "edit.find" => Action::Find(false),
            "edit.replace" => Action::Find(true),
            "edit.find_next" => Action::FindNext,
            "edit.find_prev" => Action::FindPrev,
            "edit.deselect" => Action::Deselect,
            "edit.delete" => Action::Delete,
            "edit.duplicate" => Action::Duplicate,
            "edit.rotate" => Action::Rotate,
            "edit.increment" => Action::IncrementPart,
            "edit.find_similar" => Action::FindSimilarDialog,
            "view.assembly" => Action::SwitchView(None, crate::pcb::view_switch::BoardView::Assembly),
            "view.2d" => Action::View3d(false),
            "view.3d" => Action::View3d(true),
            "view.fit_doc_sch" | "view.fit_board" => Action::Fit(Fit::Paper),
            "view.fit_all" => Action::Fit(Fit::Content),
            "view.selected" => Action::ZoomSelected,
            "view.zoom_in" => Action::Zoom(1.25),
            "view.zoom_out" => Action::Zoom(0.8),
            "view.flip" => Action::FlipBoard,
            "view.fullscreen" => Action::FullScreen,
            "view.units" => Action::ToggleUnits,
            "view.grid_cycle" => Action::GridCmd(super::grids::GridCmd::Cycle(true)),
            "view.grid_cycle_back" => Action::GridCmd(super::grids::GridCmd::Cycle(false)),
            "view.single_layer" => Action::ToggleSingleLayer,
            "project.validate" => Action::Compile(None),
            "project.next_msg" => Action::CrossProbeMsg(1),
            "project.prev_msg" => Action::CrossProbeMsg(-1),
            "project.docs" => Action::ProjectDocs,
            "project.close_docs" => Action::CloseProjectDocs(None),
            "project.variants" => Action::Variants(None),
            "project.options" => Action::ProjectOptions(None),
            "place.part" => Action::PlacePartDialog,
            "place.power" => Action::PlacePower("Power Port"),
            "place.ground" => Action::PlacePower("Ground Port"),
            "place.wire" => Action::SetTool(Tool::Wire),
            "place.net_label" => Action::SetTool(Tool::Label),
            "place.port" => Action::SetTool(Tool::Place("Sheet Port")),
            "place.component" => Action::PlaceComponentDialog,
            "place.string" => Action::SetPcbTool(PcbTool::Text),
            "place.via" => Action::SetPcbTool(PcbTool::Via),
            "place.track" | "route.interactive" => Action::SetPcbTool(PcbTool::Route),
            "design.update_pcb" | "design.import" => Action::UpdatePcb,
            "design.rules" => Action::Rules,
            "design.classes" => Action::ClassExplorer,
            "design.board_size" => Action::DefineBoard,
            "tools.params" => Action::ShowParameters,
            "tools.annotate" => Action::Annotate,
            "tools.reset_designators" => Action::ResetDesignators,
            "tools.cross_probe" => Action::CrossProbe,
            "tools.drc" => Action::Drc,
            "tools.place_selected" => Action::PlaceSelectedComponents,
            "tools.teardrops" => Action::TeardropsDialog,
            "tools.stitch" => Action::StitchDialog,
            "tools.shield" => Action::ShieldDialog,
            "tools.stitch_remove" => Action::RemoveViaGroup(dlg_stitching::GroupKind::Stitching, None),
            "tools.shield_remove" => Action::RemoveViaGroup(dlg_stitching::GroupKind::Shielding, None),
            "tools.equalize" => Action::EqualizeLengths,
            "tools.reset_markers" => Action::ResetErrorMarkers,
            "tools.violations" => Action::BrowseViolations,
            "tools.mcp" => Action::McpDialog,
            "tools.preferences" => Action::Preferences,
            "route.unroute_all" => Action::UnrouteAll,
            "reports.bom" => Action::OpenBom,
            "reports.hierarchy" => Action::ReportHierarchy,
            "reports.measure" => Action::MeasureTool,
            "reports.measure_selected" => Action::MeasureSelected,
            "reports.board_info" => Action::BoardInfo,
            "window.close_all" => Action::CloseAll,
            "help.shortcuts" => Action::Help(2),
            "help.about" => Action::About,
            _ => return None,
        })
        .filter(|_| keys::find(id).is_some_and(|c| c.scope.applies(kind)))
    }

    /// Menu entry text -> key text for the open document, for the menus to show.
    pub(super) fn menu_key_map(&self) -> HashMap<String, String> {
        let kind = self.kind_tag();
        let mut m = HashMap::new();
        for c in keys::COMMANDS.iter().filter(|c| c.scope.applies(kind)) {
            m.insert(c.label.to_string(), self.key_of(c.id));
        }
        m.insert("Nothing to Undo".into(), self.key_of("edit.undo"));
        m.insert("Nothing to Redo".into(), self.key_of("edit.redo"));
        m
    }

    pub(super) fn shortcuts(&mut self, ctx: &egui::Context, acts: &mut Vec<Action>) {
        // The power symbols window reads the undo keys itself (its own undo), so the schematic's do not run under it.
        let typing = ctx.wants_keyboard_input() || matches!(self.dialog, Some(Dialog::PowerSymbols(_)));
        // Delete in the DRC tab removes its picked rows, not the board's selection.
        if !typing && self.drc_tab.take_delete_key(ctx) {
            acts.push(Action::DrcRemovePicked);
        }
        let kind = self.kind_tag();
        let mut list: Vec<(KeyboardShortcut, &'static str, bool)> = keys::COMMANDS
            .iter()
            .filter(|c| c.scope.applies(kind))
            .filter_map(|c| Some((keys::parse(&self.key_of(c.id))?, c.id, c.global)))
            // Space turns the selection through the canvas (only while the pointer is over it, and while a part is
            // placed), so the global list does not take it.
            .filter(|(k, id, _)| !(*id == "edit.rotate" && k.logical_key == Key::Space))
            .collect();
        // Backspace is the route tool's "take back the last step" while routing, so it does not delete there.
        let route_tool = self
            .active
            .and_then(|id| self.states.get(&id))
            .is_some_and(|s| s.pcb.tool == crate::pcb::PcbTool::Route);
        for c in keys::COMMANDS.iter().filter(|c| c.scope.applies(kind)) {
            if let Some(key) = keys::alternate(c.id).filter(|k| *k != Key::Backspace || !route_tool) {
                list.push((KeyboardShortcut::new(egui::Modifiers::NONE, key), c.id, c.global));
            }
        }
        // Longer combinations first, so Shift+Ctrl+F3 isn't taken by F3.
        list.sort_by_key(|(k, _, _)| std::cmp::Reverse(keys::weight(k)));
        // A library canvas reads these keys itself; its menu commands are posted as keys (see `edit_ui.rs`), so
        // the shortcut must not run them a second time.
        let lib = matches!(self.active_kind(), Some(DocKind::LibDoc(_)));
        let mut hits: Vec<&'static str> = vec![];
        ctx.input_mut(|i| {
            for (k, id, global) in &list {
                if (!typing || *global) && consume_ctrl_shortcut(i, k) {
                    hits.push(id);
                }
            }
            if typing {
                return;
            }
            if i.key_pressed(Key::Home) && !lib {
                acts.push(Action::Fit(Fit::Content));
            }
            if i.consume_key(egui::Modifiers::COMMAND, Key::A) && !lib {
                acts.push(Action::SelectAll);
            }
            for e in &i.events {
                match e {
                    egui::Event::Copy if !lib => acts.push(Action::Copy),
                    egui::Event::Cut if !lib => acts.push(Action::Cut),
                    egui::Event::Paste(_) if !lib => acts.push(Action::Paste),
                    _ => {}
                }
            }
        });
        for id in hits {
            if let Some(a) = self.cmd_action(id) {
                if lib && super::edit_ui::library_keys_of(&a).is_some() {
                    continue;
                }
                acts.push(a);
            }
        }
    }
}

impl WorkbenchApp {
    /// Tab grows the selection in the board and the schematic (see `pcb::select_connected` and
    /// `sheet::select_connected`). It is taken out of the input before egui's focus traversal sees
    /// it, and only when the selection can grow (a track, a line, a wire) and no text field has the
    /// keyboard; otherwise Tab goes on as before.
    pub(crate) fn tab_select(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let is_tab = |e: &egui::Event| matches!(e, egui::Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if *modifiers == egui::Modifiers::NONE);
        if ctx.wants_keyboard_input() || !raw.events.iter().any(is_tab) {
            return;
        }
        let Some(id) = self.active else { return };
        let is_board = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(_)) => true,
            Some(DocKind::Sheet(_)) => false,
            _ => return,
        };
        self.state(id);
        let presses = raw.events.iter().filter(|e| is_tab(e)).count();
        let grew = if is_board {
            let Some(Document { kind: DocKind::Pcb(pcb), .. }) = find_doc(&self.ws, id) else {
                return;
            };
            let st = &mut self.states.get_mut(&id).unwrap().pcb;
            if !pcb::select_connected::applies(st) {
                return;
            }
            raw.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::Tab, .. }));
            for _ in 0..presses {
                pcb::select_connected::press(pcb, st);
            }
            true
        } else {
            let Some(Document {
                kind: DocKind::Sheet(sheet), ..
            }) = find_doc(&self.ws, id)
            else {
                return;
            };
            let st = &mut self.states.get_mut(&id).unwrap().sheet;
            if !sheet::select_connected::applies(st, sheet) {
                return;
            }
            raw.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::Tab, .. }));
            for _ in 0..presses {
                sheet::select_connected::press(sheet, st);
            }
            true
        };
        if grew {
            ctx.request_repaint();
        }
    }
}

/// Consumes a press of `k`. A "Ctrl+X" shortcut is parsed with `Modifiers::COMMAND`, which is the
/// Command key on macOS; on a Mac the physical Control key is a different modifier (`ctrl`), so a
/// Command-only pattern would never fire for it. Such a shortcut also accepts that key. Command+X
/// still matches the first pattern, so nothing is lost.
pub(crate) fn consume_ctrl_shortcut(i: &mut egui::InputState, k: &egui::KeyboardShortcut) -> bool {
    if i.consume_shortcut(k) {
        return true;
    }
    if k.modifiers.command && !k.modifiers.ctrl {
        let physical = egui::KeyboardShortcut::new(
            egui::Modifiers {
                command: false,
                ctrl: true,
                ..k.modifiers
            },
            k.logical_key,
        );
        return i.consume_shortcut(&physical);
    }
    false
}

// ---------------------------------------------------------------------------------------------
// New project documents. The creation functions are small and `pub(crate)`: the
// new-project template and the MCP tools call them as well.

/// The project's name without its ".PrjPcb" extension: the stem of the names of new documents.
pub(crate) fn project_stem(name: &str) -> &str {
    match name.len().checked_sub(7) {
        Some(n) if name.get(n..).is_some_and(|e| e.eq_ignore_ascii_case(".PrjPcb")) => &name[..n],
        _ => name,
    }
}

/// The first board of a project: (document id, document name, board).
pub(crate) fn first_board(project: &Project) -> Option<(u64, &str, &Pcb)> {
    project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Pcb(p) => Some((d.id, d.name.as_str(), &**p)),
        _ => None,
    })
}

/// "<project stem>.<ext>" when that name is free, else "<project stem><n>.<ext>" with the first
/// free n from 1 (the numbering of the other new documents).
pub(crate) fn project_doc_name(ws: &Workspace, project: &Project, ext: &str) -> String {
    let stem = project_stem(&project.name);
    let taken = |n: &str| ws.projects.iter().flat_map(|p| p.docs.iter()).any(|d| d.name == n);
    let first = format!("{stem}.{ext}");
    if !taken(&first) {
        return first;
    }
    let mut n = 1;
    loop {
        let name = format!("{stem}{n}.{ext}");
        if !taken(&name) {
            return name;
        }
        n += 1;
    }
}

/// File extension of a new project document kind.
pub(crate) fn project_doc_ext(kind: NewKind) -> &'static str {
    match kind {
        NewKind::Sheet => "SchDoc",
        NewKind::Pcb => "PcbDoc",
        NewKind::Bom => "BomDoc",
        NewKind::Script => "pas",
        NewKind::Stackup => "StackupDoc",
        NewKind::Rules => "RulesDoc",
        NewKind::Library => "LibDoc",
        NewKind::Variants => "VariantsDoc",
        NewKind::OutJob => "OutJob",
        NewKind::Drawing => "DrawDoc",
        NewKind::Assembly => "AsmDoc",
    }
}

/// A stack-up document: a copy of the first board's stack (default when there is no board).
pub(crate) fn new_stackup_doc(project: &Project) -> DocKind {
    DocKind::Stackup(Box::new(first_board(project).map(|(_, _, p)| p.stackup.clone()).unwrap_or_default()))
}

/// A rules document: a copy of the first board's rules (default when there is no board).
pub(crate) fn new_rules_doc(project: &Project) -> DocKind {
    DocKind::Rules(Box::new(first_board(project).map(|(_, _, p)| p.rules.clone()).unwrap_or_default()))
}

/// A project library, empty.
pub(crate) fn new_library_doc() -> DocKind {
    DocKind::Library(Box::default())
}

/// The variants document (the variant contents stay in `Project::variant_defs`).
pub(crate) fn new_variants_doc() -> DocKind {
    DocKind::Variants
}

/// An output job: a copy of the project's legacy output job.
pub(crate) fn new_outjob_doc(project: &Project) -> DocKind {
    DocKind::OutJob(Box::new(project.output_job.clone()))
}

/// An empty drawing.
pub(crate) fn new_drawing_doc() -> DocKind {
    DocKind::Drawing(Box::default())
}

/// An assembly holding the project's first board (no items when the project has no board).
pub(crate) fn new_assembly_doc(project: &Project) -> DocKind {
    let items = first_board(project)
        .map(|(id, name, _)| {
            vec![AssemblyItem {
                name: name.trim_end_matches(".PcbDoc").to_string(),
                source: AssemblySource::Board { doc: id },
                offset: [Nm::ZERO; 3],
                rot_deg: [0.0; 3],
                color: None,
                visible: true,
                locked: false,
                embedded: None,
            }]
        })
        .unwrap_or_default();
    DocKind::Assembly(Box::new(Assembly { items, ..Default::default() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_project(name: &str) -> Project {
        Project {
            next_net_no: 0,
            name: name.into(),
            variants: vec![],
            current_variant: 0,
            docs: vec![Document {
                id: 5,
                name: "Board.PcbDoc".into(),
                kind: DocKind::Pcb(Box::default()),
            }],
            variant_defs: vec![],
            net_classes: vec![],
            output_job: OutputJob::default(),
            erc_matrix: None,
            origins: vec![],
            version: Default::default(),
            sheet_template: None,
            folder: String::new(),
            options: Default::default(),
        }
    }

    /// Closing a tab (the X on the tab, middle click or the menu all send `CloseTab`) removes only that tab;
    /// when it was the active one, the neighbour on its right (or left, at the end) becomes active.
    #[test]
    fn close_tab_removes_the_tab_and_activates_a_neighbour() {
        let ctx = egui::Context::default();
        let mut app = WorkbenchApp::new_headless();
        let mut a = board_project("A.PrjPcb");
        let mut b = board_project("B.PrjPcb");
        let mut c = board_project("C.PrjPcb");
        a.docs[0].id = 11;
        b.docs[0].id = 12;
        c.docs[0].id = 13;
        app.ws.projects.extend([a, b, c]);
        app.tabs = vec![11, 12, 13];
        app.active = Some(12);
        app.run(Action::CloseTab(11), &ctx);
        assert_eq!(app.tabs, vec![12, 13], "only the closed tab goes");
        assert_eq!(app.active, Some(12), "closing a background tab keeps the active one");
        app.run(Action::CloseTab(12), &ctx);
        assert_eq!(app.tabs, vec![13]);
        assert_eq!(app.active, Some(13), "the neighbour takes over");
        app.run(Action::CloseTab(13), &ctx);
        assert!(app.tabs.is_empty());
        assert_eq!(app.active, None);
        app.run(Action::CloseTab(13), &ctx);
        assert!(app.tabs.is_empty(), "closing a tab that is not open does nothing");
    }

    #[test]
    fn stem_drops_the_project_extension() {
        assert_eq!(project_stem("DemoBoard.PrjPcb"), "DemoBoard");
        assert_eq!(project_stem("Amp.prjpcb"), "Amp");
        assert_eq!(project_stem("Plain"), "Plain");
        assert_eq!(project_stem("Ü.PrjPc"), "Ü.PrjPc");
    }

    /// Every kind created through the action gets its extension and the project's stem; a second
    /// document of a kind is numbered; the Variants document is never added twice.
    #[test]
    fn each_new_kind_gets_a_unique_named_document() {
        let ctx = egui::Context::default();
        let mut app = WorkbenchApp::new_headless();
        app.ws.projects.push(board_project("Test.PrjPcb"));
        let pi = app.ws.projects.len() - 1;
        let kinds = [
            (NewKind::Stackup, "StackupDoc"),
            (NewKind::Rules, "RulesDoc"),
            (NewKind::Library, "LibDoc"),
            (NewKind::Variants, "VariantsDoc"),
            (NewKind::OutJob, "OutJob"),
            (NewKind::Drawing, "DrawDoc"),
            (NewKind::Assembly, "AsmDoc"),
        ];
        for (k, ext) in kinds {
            let before = app.ws.projects[pi].docs.len();
            app.run(Action::AddTo(pi, k), &ctx);
            if k == NewKind::Variants {
                app.run(Action::AddTo(pi, k), &ctx);
            }
            let docs = &app.ws.projects[pi].docs;
            assert_eq!(docs.len(), before + 1, "one {ext} added");
            assert_eq!(docs[before].name, format!("Test.{ext}"));
        }
        let docs = &app.ws.projects[pi].docs;
        assert!(matches!(docs[1].kind, DocKind::Stackup(_)));
        assert!(matches!(docs[2].kind, DocKind::Rules(_)));
        assert!(matches!(docs[3].kind, DocKind::Library(_)));
        assert!(matches!(docs[4].kind, DocKind::Variants));
        assert!(matches!(docs[5].kind, DocKind::OutJob(_)));
        assert!(matches!(docs[6].kind, DocKind::Drawing(_)));
        assert!(matches!(&docs[7].kind, DocKind::Assembly(a) if a.items.len() == 1));
        // a second stack-up gets the next number, and names stay unique across the workspace
        app.run(Action::AddTo(pi, NewKind::Stackup), &ctx);
        let names: Vec<String> = app.ws.projects.iter().flat_map(|p| p.docs.iter()).map(|d| d.name.clone()).collect();
        assert!(names.iter().any(|n| n == "Test1.StackupDoc"), "{names:?}");
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "document names are unique");
    }

    /// The MCP tool `create_document` takes the document type names and refuses a second Variants.
    #[test]
    fn mcp_create_document_accepts_the_new_kinds() {
        let mut app = WorkbenchApp::new_headless();
        app.ws.projects.push(board_project("Mcp.PrjPcb"));
        let pi = app.ws.projects.len() - 1;
        let types = [
            ("stackup", "StackupDoc"),
            ("rules", "RulesDoc"),
            ("library", "LibDoc"),
            ("variants", "VariantsDoc"),
            ("outjob", "OutJob"),
            ("drawing", "DrawDoc"),
            ("assembly", "AsmDoc"),
        ];
        for (t, ext) in types {
            let out = app.mcp_call("create_document", &serde_json::json!({"project": "Mcp", "type": t}));
            assert!(out.is_ok(), "{t}: {out:?}");
            let name = format!("Mcp.{ext}");
            assert!(app.ws.projects[pi].docs.iter().any(|d| d.name == name), "{name} created");
        }
        assert!(app
            .mcp_call("create_document", &serde_json::json!({"project": "Mcp", "type": "variants"}))
            .is_err());
        assert!(app
            .mcp_call("create_document", &serde_json::json!({"project": "Mcp", "type": "nonsense"}))
            .is_err());
        assert_eq!(app.ws.projects[pi].docs.iter().filter(|d| matches!(d.kind, DocKind::Variants)).count(), 1);
    }

    #[test]
    fn stack_and_rules_copy_the_first_board() {
        let mut project = board_project("Copy.PrjPcb");
        if let DocKind::Pcb(p) = &mut project.docs[0].kind {
            p.stackup = Stackup::with_copper_layers(4);
        }
        let DocKind::Stackup(s) = new_stackup_doc(&project) else { panic!("stack-up") };
        assert_eq!(*s, Stackup::with_copper_layers(4));
        let DocKind::Rules(r) = new_rules_doc(&project) else { panic!("rules") };
        assert_eq!(*r, RuleSet::default());
        let empty = Project {
            docs: vec![],
            ..board_project("E.PrjPcb")
        };
        let DocKind::Stackup(s) = new_stackup_doc(&empty) else { panic!("stack-up") };
        assert_eq!(*s, Stackup::default());
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;
    use egui::{Event, Key, Modifiers, RawInput};

    /// Runs one pass with a press of `key` under `mods` and reports whether shortcut `pattern` fires.
    fn fires(key: Key, mods: Modifiers, pattern: &str) -> bool {
        let ctx = egui::Context::default();
        let mut raw = RawInput::default();
        raw.events.push(Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: mods,
        });
        ctx.begin_pass(raw);
        let k = keys::parse(pattern).expect("shortcut text");
        let hit = ctx.input_mut(|i| consume_ctrl_shortcut(i, &k));
        let _ = ctx.end_pass();
        hit
    }

    /// The physical Control key on a Mac: `ctrl` set, Command not.
    const CTRL: Modifiers = Modifiers {
        alt: false,
        ctrl: true,
        shift: false,
        mac_cmd: false,
        command: false,
    };
    /// The Command key on a Mac (on other systems the same press sets `ctrl`, which CTRL covers).
    const CMD: Modifiers = Modifiers {
        alt: false,
        ctrl: false,
        shift: false,
        mac_cmd: true,
        command: true,
    };

    #[test]
    fn ctrl_w_fires_with_physical_ctrl_and_with_command() {
        assert!(fires(Key::W, CTRL, "Ctrl+W"), "physical Control must trigger Ctrl+W");
        assert!(fires(Key::W, CMD, "Ctrl+W"), "Command must trigger Ctrl+W too");
        assert!(!fires(Key::W, Modifiers::NONE, "Ctrl+W"), "a plain W must not");
        assert!(!fires(Key::Q, CTRL, "Ctrl+W"), "another key must not");
    }

    #[test]
    fn shift_ctrl_keeps_its_own_meaning() {
        let shift_ctrl = Modifiers { shift: true, ..CTRL };
        assert!(fires(Key::F3, shift_ctrl, "Shift+Ctrl+F3"));
        assert!(fires(Key::F3, Modifiers { shift: true, ..CMD }, "Shift+Ctrl+F3"));
    }

    #[test]
    fn ctrl_w_is_wire_on_a_sheet_and_route_on_a_board() {
        // One Ctrl+W per open document kind: the schematic gets Wire, the PCB gets Route.
        let wire = keys::find("place.wire").unwrap();
        let route = keys::find("route.interactive").unwrap();
        assert_eq!((wire.default, route.default), ("Ctrl+W", "Ctrl+W"));
        assert!(wire.scope.applies(1) && !wire.scope.applies(2));
        assert!(route.scope.applies(2) && !route.scope.applies(1));
    }
}
