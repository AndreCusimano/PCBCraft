//! The new Preferences window: the pages on the left with a search field on top, the page on the
//! right under a header box. It edits the same `Prefs` draft as the classic window (`dialogs::prefs_ui`), so both
//! windows read and write the same fields. "New" / "Classic" at the top right switch between the two windows and
//! keep the draft; the choice is written to `prefs.classic_preferences`.

use super::dialogs::{keys_page, PrefsResult, PREF_TREE};
use super::*;
use crate::ui_kit::{self, pal, ComboW};

/// A page of the new window: its name, two lines of help, and the labels of its rows (the search reads them).
pub(super) struct Page2 {
    /// Name in the list and the key of the page.
    pub(super) key: &'static str,
    /// Two short lines that say what the page is for.
    pub(super) help: &'static str,
    /// The row labels of the page, for the search.
    pub(super) rows: &'static [&'static str],
}

/// The pages of the new window, in the order of the list.
pub(super) const PAGES2: &[Page2] = &[
    Page2 {
        key: "General",
        help: "Startup of the program, units of the boards and schematics, and the Projects panel.",
        rows: &[
            "Reopen Last Project Group",
            "Show Projects Panel on Start",
            "Board Units",
            "Schematic Units",
            "Open Document Marker",
            "Validated Project Check Mark",
        ],
    },
    Page2 {
        key: "Folders",
        help: "Where the libraries, projects, KiCad files and backups are kept. Applied when you click OK or Apply.",
        rows: &["Libraries Folder", "Projects Folder", "KiCad Folder", "Backup Folder"],
    },
    Page2 {
        key: "Backup",
        help: "Autosave copies of the modified documents, and how many copies of the project group are kept.",
        rows: &["Autosave", "Every (min)", "Copies Kept"],
    },
    Page2 {
        key: "New Documents",
        help: "The templates a new project takes, and the sheet size, grid and board size of new documents.",
        rows: &[
            "Title Block",
            "Stack-Up",
            "Rules",
            "Output Job",
            "Sheet Size",
            "Snap Grid",
            "Snap To Hotspots",
            "Board Size (W, H)",
            "Routing Width",
            "Open in 3D",
        ],
    },
    Page2 {
        key: "Schematic",
        help: "Behaviour of the schematic editor.",
        rows: &["Annotate Also Updates Board Designators"],
    },
    Page2 {
        key: "PCB Editor",
        help: "Checks run while you edit a board.",
        rows: &["Live DRC On for New Sessions"],
    },
    Page2 {
        key: "Shortcut Keys",
        help: "Every command with its key. Click a key and press the new one; Esc cancels.",
        rows: &[],
    },
    Page2 {
        key: "Script Editor",
        help: "Font size and line numbers of the script editor.",
        rows: &["Font Size", "Line Numbers"],
    },
    Page2 {
        key: "MCP Server",
        help: "Lets AI assistants work with this app on this computer. Only programs on this computer can connect.",
        rows: &["Enable", "Local Port", "Status", "Address"],
    },
];

/// The page keys of the classic window ("Group/Page") and of the new one, as pairs. The classic window's
/// first key for a new page is the one `page_key` returns when switching back.
const PAGE_MAP: &[(&str, &str)] = &[
    ("System/General", "General"),
    ("System/View", "General"),
    ("System/Projects Panel", "General"),
    ("System/Default Locations", "Folders"),
    ("Data Management/File-based Libraries", "Folders"),
    ("Data Management/Backup", "Backup"),
    ("System/Project Defaults", "New Documents"),
    ("Data Management/Templates", "New Documents"),
    ("Schematic/General", "Schematic"),
    ("PCB Editor/General", "PCB Editor"),
    ("System/Shortcut Keys", "Shortcut Keys"),
    ("Text Editors/Display", "Script Editor"),
    ("System/MCP Server", "MCP Server"),
];

/// The page key `page` has in the window of the given kind: a classic key ("System/General") becomes the new name
/// ("General") for the new window, and the reverse for the classic one. Keys with no counterpart stay as they are.
pub(super) fn page_key(page: &str, classic: bool) -> String {
    if classic {
        if let Some((old, _)) = PAGE_MAP.iter().find(|(_, new)| *new == page) {
            return old.to_string();
        }
    } else if let Some((_, new)) = PAGE_MAP.iter().find(|(old, _)| *old == page) {
        return new.to_string();
    }
    page.to_string()
}

/// The pages the search shows: those whose name, help or row labels contain `q`. An empty `q` shows all.
pub(super) fn pages_matching(q: &str) -> Vec<&'static str> {
    let q = q.trim().to_lowercase();
    PAGES2
        .iter()
        .filter(|p| {
            q.is_empty() || p.key.to_lowercase().contains(&q) || p.help.to_lowercase().contains(&q) || p.rows.iter().any(|r| r.to_lowercase().contains(&q))
        })
        .map(|p| p.key)
        .collect()
}

/// True when a row label contains the search text `q` (already trimmed and lower case); an empty search matches nothing.
pub(super) fn row_hit(q: &str, label: &str) -> bool {
    !q.is_empty() && label.to_lowercase().contains(q)
}

/// The "New" / "Classic" choice at the top right of a Preferences window. `classic` is the window now shown; the
/// result is the window to switch to (`Some(true)` = Classic) when the other one is clicked.
pub(super) fn switch_row(ui: &mut egui::Ui, classic: bool) -> Option<bool> {
    let mut out = None;
    // A fixed-height line: a right-to-left layout would take all the height left in the window.
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 24.0), Layout::right_to_left(Align::Center), |ui| {
        // Right to left: the first one added is the rightmost.
        for (label, to_classic, tip) in [
            ("Classic", true, "Classic window: the tree of pages"),
            ("New", false, "New window: pages with a search and a header"),
        ] {
            let on = classic == to_classic;
            if ui.selectable_label(on, label).on_hover_text(tip).clicked() && !on {
                out = Some(to_classic);
            }
        }
    });
    out
}

/// A property row whose label the search may highlight: the highlight is painted behind the row.
fn row<R>(ui: &mut egui::Ui, q: &str, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let slot = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    let r = ui_kit::prop_row(ui, label, add);
    highlight(ui, slot, top, row_hit(q, label));
    r
}

/// Paints the highlight of a row that matched the search, behind it (`slot` was reserved before the row).
fn highlight(ui: &mut egui::Ui, slot: egui::layers::ShapeIdx, top: f32, hit: bool) {
    if hit {
        let (l, r) = (ui.max_rect().left(), ui.max_rect().right());
        let rect = egui::Rect::from_min_max(pos2(l, top), pos2(r, ui.cursor().top()));
        ui.painter().set(slot, egui::Shape::rect_filled(rect, 2.0, pal::ACCENT.gamma_multiply(0.25)));
    }
}

/// A checkbox row: the text beside the box, in the grid's full width, so long names are not cut.
fn check_row(ui: &mut egui::Ui, q: &str, label: &str, value: &mut bool) {
    let slot = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    ui_kit::in_form(ui, |ui| ui.checkbox(value, label));
    ui.add_space(2.0);
    highlight(ui, slot, top, row_hit(q, label));
}

/// A section header that can be folded, keyed by the page ("Preferences › Page › Section").
fn sec(ui: &mut egui::Ui, page: &str, title: &str) -> bool {
    ui_kit::section_mem(ui, &format!("Preferences › {page} › {title}"), title)
}

/// A folder row: the label above, then the path with Browse… (the form's width, under the label).
fn folder_row(ui: &mut egui::Ui, q: &str, label: &str, hint: &str, value: &mut String) {
    let slot = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    ui_kit::prop_row(ui, label, |ui| {
        let tip = if value.is_empty() { hint.to_string() } else { format!("{value}\n{hint}") };
        ui.add(egui::TextEdit::singleline(value).desired_width(ui.available_width()).hint_text("(default)"))
            .on_hover_text(tip);
    });
    ui_kit::prop_row(ui, "", |ui| {
        if ui.button("Browse…").clicked() {
            let mut dialog = rfd::FileDialog::new().set_title("Choose a folder");
            if Path::new(value.trim()).is_dir() {
                dialog = dialog.set_directory(value.trim());
            }
            if let Some(folder) = dialog.pick_folder() {
                *value = folder.display().to_string();
            }
        }
    });
    highlight(ui, slot, top, row_hit(q, label));
}

impl WorkbenchApp {
    /// The contents of the new Preferences window. Returns the button pressed, or `Switch` when "Classic" is clicked.
    pub(super) fn prefs_ui2(
        &mut self,
        ui: &mut egui::Ui,
        page: &mut String,
        find: &mut String,
        draft: &mut Prefs,
        keys_ui: &mut crate::app::KeysUi,
    ) -> PrefsResult {
        if let Some(classic) = switch_row(ui, false) {
            return PrefsResult::Switch(classic);
        }
        let mut r = PrefsResult::None;
        let q = find.trim().to_lowercase();
        if !PAGES2.iter().any(|p| p.key == page.as_str()) {
            *page = "General".into();
        }
        let total = ui.available_size();
        let body_h = (total.y - 40.0).max(300.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(220.0, body_h), |ui| {
                ui.vertical(|ui| {
                    ui_kit::search_field(ui, find, "Search preferences");
                    ui.add_space(4.0);
                    let shown = pages_matching(find);
                    if !shown.is_empty() && !shown.contains(&page.as_str()) {
                        *page = shown[0].to_string();
                    }
                    egui::Frame::default()
                        .fill(pal::FIELD)
                        .stroke(Stroke::new(1.0_f32, pal::BORDER))
                        .show(ui, |ui| {
                            ui.set_min_size(vec2(216.0, body_h - 36.0));
                            ui.set_max_size(vec2(216.0, body_h - 36.0));
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for key in shown {
                                let (rr, _) = ui_kit::tree_row(ui, 0, None, None, key, false, page == key);
                                if rr.clicked() {
                                    *page = key.to_string();
                                    keys_ui.capture = None;
                                }
                            }
                        });
                });
            });
            ui.add_space(8.0);
            let pw = ui.available_width();
            ui.allocate_ui(vec2(pw, body_h), |ui| {
                egui::Frame::default()
                    .fill(Color32::from_rgb(0x33, 0x33, 0x33))
                    .stroke(Stroke::new(1.0_f32, pal::BORDER))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_size(vec2(pw - 22.0, body_h - 22.0));
                        ui.set_max_size(vec2(pw - 22.0, body_h - 22.0));
                        ui.vertical(|ui| {
                            let help = PAGES2.iter().find(|p| p.key == page.as_str()).map(|p| p.help).unwrap_or("");
                            egui::Frame::default()
                                .fill(pal::FIELD)
                                .stroke(Stroke::new(1.0_f32, pal::BORDER))
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_min_width(pw - 60.0);
                                    ui.label(RichText::new(page.as_str()).size(16.0).strong());
                                    ui.weak(help);
                                });
                            ui.add_space(8.0);
                            if page == "Shortcut Keys" {
                                keys_page(ui, draft, keys_ui);
                            } else {
                                egui::ScrollArea::vertical().id_salt("pref2_page").auto_shrink([false, false]).show(ui, |ui| {
                                    self.pref2_page(ui, page, &q, draft);
                                });
                            }
                        });
                    });
            });
        });
        ui.add_space(6.0);
        match ui_kit::settings_footer(ui, true, "Set To Defaults") {
            Some(ui_kit::Footer::Reset) => {
                let groups = draft.recent_groups.clone();
                let projects = draft.recent_projects.clone();
                let classic = draft.classic_preferences;
                *draft = Prefs::default();
                draft.recent_groups = groups;
                draft.recent_projects = projects;
                draft.classic_preferences = classic;
            }
            Some(ui_kit::Footer::Apply) => r = PrefsResult::Apply,
            Some(ui_kit::Footer::Cancel) => r = PrefsResult::Cancel,
            Some(ui_kit::Footer::Ok) => r = PrefsResult::Ok,
            None => {}
        }
        r
    }

    /// The rows of one page of the new window (not the Shortcut Keys page, which has its own table).
    fn pref2_page(&mut self, ui: &mut egui::Ui, page: &str, q: &str, p: &mut Prefs) {
        match page {
            "General" => {
                if sec(ui, page, "Startup") {
                    check_row(ui, q, "Reopen Last Project Group", &mut p.reopen_last);
                    check_row(ui, q, "Show Projects Panel on Start", &mut p.projects_on_start);
                }
                ui.add_space(6.0);
                if sec(ui, page, "Units") {
                    row(ui, q, "Board Units", |ui| {
                        ui_kit::combo(ui, "pref2_board_units", if p.units_mm { "mm" } else { "mil" }, ComboW::Medium, |ui| {
                            ui.selectable_value(&mut p.units_mm, true, "mm");
                            ui.selectable_value(&mut p.units_mm, false, "mil");
                        });
                    });
                    row(ui, q, "Schematic Units", |ui| {
                        ui_kit::combo(ui, "pref2_sheet_units", if p.sheet_inch { "in" } else { "mm" }, ComboW::Medium, |ui| {
                            ui.selectable_value(&mut p.sheet_inch, false, "mm");
                            ui.selectable_value(&mut p.sheet_inch, true, "in");
                        });
                    });
                }
                ui.add_space(6.0);
                if sec(ui, page, "Projects Panel") {
                    check_row(ui, q, "Open Document Marker", &mut p.show_open_markers);
                    check_row(ui, q, "Validated Project Check Mark", &mut p.show_checks);
                }
            }
            "Folders" => {
                if sec(ui, page, "Folders") {
                    folder_row(
                        ui,
                        q,
                        "Libraries Folder",
                        "Each library is a folder in this one. Applied when you click OK or Apply.",
                        &mut p.library_dir,
                    );
                    folder_row(
                        ui,
                        q,
                        "Projects Folder",
                        "New projects are created here, each in its own folder. Open starts here.",
                        &mut p.workspace_dir,
                    );
                    folder_row(
                        ui,
                        q,
                        "KiCad Folder",
                        "The KiCad folder with symbols, footprints and 3dmodels. Leave empty to use the installed KiCad.",
                        &mut p.kicad_dir,
                    );
                    folder_row(
                        ui,
                        q,
                        "Backup Folder",
                        "Leave empty for a History folder next to the project group file.",
                        &mut p.backup_dir,
                    );
                }
            }
            "Backup" => {
                if sec(ui, page, "Autosave") {
                    check_row(ui, q, "Autosave", &mut p.autosave);
                    row(ui, q, "Every (min)", |ui| ui.add(egui::DragValue::new(&mut p.autosave_minutes).range(1..=120)));
                }
                ui.add_space(6.0);
                if sec(ui, page, "Copies") {
                    row(ui, q, "Copies Kept", |ui| ui.add(egui::DragValue::new(&mut p.backup_copies).range(1..=50)));
                    ui.weak("The oldest copies of the project group are deleted after each backup.");
                }
            }
            "New Documents" => {
                self.project_defaults_page(ui, p);
                ui.add_space(6.0);
                if sec(ui, page, "Schematic") {
                    row(ui, q, "Sheet Size", |ui| {
                        ui_kit::combo(ui, "pref2_paper", p.default_paper.clone(), ComboW::Medium, |ui| {
                            for (n, _, _) in PAPER_SIZES {
                                ui.selectable_value(&mut p.default_paper, n.to_string(), n);
                            }
                        });
                    });
                    row(ui, q, "Snap Grid", |ui| {
                        ui_kit::combo(
                            ui,
                            "pref2_grid",
                            sheet::fmt_units(p.default_grid, !p.sheet_inch, crate::model::DEFAULT_UNIT_MM),
                            ComboW::Medium,
                            |ui| {
                                for g in sheet::GRIDS {
                                    ui.selectable_value(&mut p.default_grid, g, sheet::fmt_units(g, !p.sheet_inch, crate::model::DEFAULT_UNIT_MM));
                                }
                            },
                        );
                    });
                    check_row(ui, q, "Snap To Hotspots", &mut p.default_hotspot);
                }
                ui.add_space(6.0);
                if sec(ui, page, "Board") {
                    row(ui, q, "Board Size (W, H)", |ui| {
                        ui.add(egui::DragValue::new(&mut p.board_w).range(5.0..=1000.0).suffix(" mm").min_decimals(1));
                        ui.add(egui::DragValue::new(&mut p.board_h).range(5.0..=1000.0).suffix(" mm").min_decimals(1));
                    });
                    row(ui, q, "Routing Width", |ui| {
                        ui.add(egui::DragValue::new(&mut p.route_width).speed(0.01).range(0.05..=5.0).suffix(" mm"))
                    });
                    check_row(ui, q, "Open in 3D", &mut p.pcb_3d);
                }
            }
            "Schematic" => {
                if sec(ui, page, "Annotation") {
                    check_row(ui, q, "Annotate Also Updates Board Designators", &mut p.back_annotate);
                }
            }
            "PCB Editor" => {
                if sec(ui, page, "Checks") {
                    check_row(ui, q, "Live DRC On for New Sessions", &mut p.online_drc);
                    ui.weak("The check runs in the background after edits. The Active Bar turns it on and off for the session.");
                }
            }
            "Script Editor" => {
                if sec(ui, page, "Font") {
                    row(ui, q, "Font Size", |ui| ui.add(egui::Slider::new(&mut p.script_font, 9.0..=24.0)));
                }
                ui.add_space(6.0);
                if sec(ui, page, "Visual") {
                    check_row(ui, q, "Line Numbers", &mut p.line_numbers);
                }
            }
            "MCP Server" => {
                if sec(ui, page, "Connection") {
                    check_row(ui, q, "Enable", &mut p.mcp_enabled);
                    row(ui, q, "Local Port", |ui| ui.add(egui::DragValue::new(&mut p.mcp_port).range(1024..=65535)));
                }
                ui.add_space(6.0);
                let (running, recent) = self.mcp_status();
                let port = self.mcp.as_ref().map(|m| m.port).unwrap_or(p.mcp_port);
                let url = format!("http://127.0.0.1:{port}/mcp");
                if sec(ui, page, "Status") {
                    row(ui, q, "Status", |ui| ui.label(ui_kit::bold_text(if running { "On" } else { "Off" })));
                    row(ui, q, "Address", |ui| {
                        ui.label(if running { url.clone() } else { "Off: turn on to listen".into() })
                    });
                    if running {
                        ui.weak(format!("{recent} request(s) in the last minute."));
                    }
                    if let Some(e) = &self.mcp_error {
                        ui.colored_label(Color32::from_rgb(0xf0, 0x70, 0x60), e);
                    }
                }
                ui.add_space(6.0);
                if sec(ui, page, "Connect an Assistant") {
                    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "pcbcraft".into());
                    let config = format!(
                        "{{\n  \"mcpServers\": {{\n    \"pcbcraft\": {{\n      \"command\": \"{}\",\n      \"args\": [\"--mcp\"]\n    }}\n  }}\n}}",
                        exe.replace('\\', "\\\\")
                    );
                    ui.weak("Add this to the MCP settings of an assistant that starts programs (Claude Desktop, Claude Code, ...).");
                    ui_kit::in_form(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut config.clone())
                                .code_editor()
                                .desired_rows(7)
                                .desired_width(ui_kit::form_width()),
                        );
                    });
                    if ui.button("Copy Settings").clicked() {
                        ui.ctx().copy_text(config.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

/// The Preferences window for `page` (a key of either window) in the window kind `classic` says. `expand` names the
/// groups to open in the classic tree (all groups open at start).
pub(super) fn make_prefs_dialog(classic: bool, page: &str, draft: Prefs, expand: &[&str]) -> Dialog {
    let page = page_key(page, classic);
    if classic {
        let mut open: HashSet<String> = PREF_TREE.iter().map(|g| g.0.to_string()).collect();
        open.extend(expand.iter().map(|s| s.to_string()));
        Dialog::Preferences {
            page,
            find: String::new(),
            draft: Box::new(draft),
            open,
            keys: Box::default(),
        }
    } else {
        Dialog::PreferencesNew {
            page,
            find: String::new(),
            draft: Box::new(draft),
            keys: Box::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_filters_pages() {
        assert_eq!(pages_matching("").len(), PAGES2.len());
        assert_eq!(pages_matching("port"), vec!["MCP Server"]);
        assert_eq!(pages_matching("drc"), vec!["PCB Editor"]);
        assert!(pages_matching("folder").contains(&"Folders"));
        assert!(pages_matching("zzz-none").is_empty());
        // Case does not matter.
        assert_eq!(pages_matching("  PORT "), vec!["MCP Server"]);
    }

    #[test]
    fn row_highlight_needs_a_search_text() {
        assert!(!row_hit("", "Autosave"));
        assert!(row_hit("auto", "Autosave"));
        assert!(!row_hit("grid", "Autosave"));
    }

    #[test]
    fn every_classic_page_with_settings_has_a_new_page() {
        for key in super::super::dialogs::PREF_DONE {
            let new = page_key(key, false);
            assert!(PAGES2.iter().any(|p| p.key == new), "{key} maps to {new}, which the new window lacks");
        }
    }

    #[test]
    fn switching_the_window_keeps_the_draft_and_the_page() {
        let mut draft = Prefs::default();
        draft.board_w = 123.0;
        draft.online_drc = false;
        let Dialog::PreferencesNew { page, draft: d, .. } = make_prefs_dialog(false, "System/Default Locations", draft.clone(), &[]) else {
            panic!("new window expected")
        };
        assert_eq!(page, "Folders");
        assert_eq!(d.board_w, 123.0);
        let Dialog::Preferences { page, draft: d, open, .. } = make_prefs_dialog(true, &page, *d, &[]) else {
            panic!("classic window expected")
        };
        assert_eq!(page, "System/Default Locations");
        assert_eq!(d.board_w, 123.0);
        assert!(!d.online_drc);
        assert!(open.contains("System"), "the classic tree opens every group");
    }

    #[test]
    fn page_keys_go_back_and_forth() {
        for p in PAGES2 {
            assert_eq!(page_key(&page_key(p.key, true), false), p.key);
        }
        assert_eq!(page_key("System/General", true), "System/General");
        assert_eq!(page_key("Folders", true), "System/Default Locations");
    }
}
