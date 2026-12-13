//! Project Options tabs: Comparator, ECO Generation, Options, Multi-Channel,
//! Parameters, Device Sheets. Each draws its tab for project `pi` and returns true when it changed
//! the project. The window and the other tabs are in `app/project_options.rs`. The settings
//! live in `Project::options` (`model/popts_b.rs`).

use super::*;
use crate::model::popts_b::*;
use crate::ui_kit::bold_text;

/// Inline draft of the Parameters and Device Sheets tabs (Add / Edit rows, the selected row, the
/// last error). Kept in egui's temporary memory, one per tab.
#[derive(Clone, Default)]
struct PoDraft {
    sel: Option<usize>,
    /// 0 = no edit open, 1 = adding, 2 = editing row `sel`.
    mode: u8,
    value: String,
    msg: String,
}

fn draft_id(tab: &str) -> egui::Id {
    egui::Id::new(("popts_b_draft", tab))
}

fn load_draft(ui: &egui::Ui, tab: &str) -> PoDraft {
    ui.ctx().data(|d| d.get_temp::<PoDraft>(draft_id(tab))).unwrap_or_default()
}

fn store_draft(ui: &egui::Ui, tab: &str, d: PoDraft) {
    ui.ctx().data_mut(|x| x.insert_temp(draft_id(tab), d));
}

fn err_text(ui: &mut egui::Ui, msg: &str) {
    if !msg.is_empty() {
        ui.label(egui::RichText::new(msg).color(egui::Color32::from_rgb(230, 90, 90)));
    }
}

impl WorkbenchApp {
    /// Comparator: the difference types (tree with a mode each) and the Object Matching Criteria.
    pub(super) fn po_comparator(&mut self, ui: &mut egui::Ui, pi: usize) -> bool {
        let Some(p) = self.ws.projects.get_mut(pi) else { return false };
        let c = &mut p.options.comparator;
        let mut changed = false;
        ui.label(bold_text("Comparison Type Description"));
        egui::ScrollArea::vertical()
            .id_salt("po_cmp_items")
            .max_height(250.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut group = "";
                for (i, item) in CompareItem::ALL.iter().copied().enumerate() {
                    if item.group() != group {
                        group = item.group();
                        ui.label(bold_text(format!("\u{25b2} {group}")));
                    }
                    ui.horizontal(|ui| {
                        ui.add_sized([340.0, 18.0], egui::Label::new(format!("    {}", item.label())));
                        let cur = c.mode(item);
                        crate::ui_kit::combo(ui, ("po_cmp_mode", i), cur.label(), crate::ui_kit::ComboW::Medium, |ui| {
                            for m in item.modes() {
                                if ui.selectable_label(*m == cur, m.label()).clicked() && *m != cur {
                                    c.set_mode(item, *m);
                                    changed = true;
                                }
                            }
                        });
                    });
                }
            });
        ui.add_space(8.0);
        ui.label(bold_text("Object Matching Criteria"));
        {
            use crate::ui_kit::table::{cell_combo, cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
            let defs = [
                ColumnDef::new("object", "Object Type", true, 130.0),
                ColumnDef::new("min_pct", "Min Match %", true, 110.0),
                ColumnDef::new("min_members", "Min Matched Members", true, 150.0),
                ColumnDef::new("name", "Use Name Matching", true, 170.0),
                ColumnDef::new("manual", "Show Manual Matching Dialog", true, 190.0),
            ];
            let mut saved = SavedColumns::load(ui.ctx(), "po_cmp_match_table", &defs);
            let ids = saved.set.visible_ids(&defs);
            let view = ListOrder::new(
                ui.ctx(),
                "po_cmp_match_table",
                &ids,
                MatchObject::ALL.len(),
                &["object", "min_pct", "min_members", "name", "manual"],
                |i, col| {
                    let obj = MatchObject::ALL[i];
                    let crit = c.criteria(obj);
                    match col {
                        "object" => SortVal::Text(obj.label().to_string()),
                        "min_pct" => SortVal::Num(crit.min_match_pct as f64),
                        "min_members" => SortVal::Num(crit.min_matched_members as f64),
                        "name" => SortVal::Text(
                            match crit.name_matching {
                                NameMatch::Never => "Never",
                                NameMatch::AfterMemberMatching => "After member matching",
                            }
                            .to_string(),
                        ),
                        _ => SortVal::Text(
                            match crit.manual_dialog {
                                ManualMatch::Never => "Never",
                                ManualMatch::ForUnmatchedObjects => "For unmatched objects",
                            }
                            .to_string(),
                        ),
                    }
                },
            );
            let mut none = None;
            let mut clicked: Option<usize> = None;
            let table = view.apply(
                Table::new("po_cmp_match_table", &[]).columns(&mut saved.set, &defs).not_selectable(),
                &mut clicked,
            );
            table.show(
                ui,
                MatchObject::ALL.len(),
                &mut none,
                &mut |ui, pos, col, rect, _| {
                    let i = view.data(pos);
                    let obj = MatchObject::ALL[i];
                    let mut crit = c.criteria(obj);
                    let before = crit;
                    match ids[col].as_str() {
                        "object" => cell_text(ui, rect, obj.label(), crate::ui_kit::pal::TEXT),
                        "min_pct" => {
                            cell_ui(ui, rect).add(egui::DragValue::new(&mut crit.min_match_pct).range(0..=100).suffix(" %"));
                        }
                        "min_members" => {
                            cell_ui(ui, rect).add(egui::DragValue::new(&mut crit.min_matched_members).range(0..=999));
                        }
                        "name" => {
                            let mut cu = cell_ui(ui, rect);
                            let text = match crit.name_matching {
                                NameMatch::Never => "Never",
                                NameMatch::AfterMemberMatching => "After member matching",
                            };
                            cell_combo(&mut cu, ("po_cmp_name", i), text, |ui| {
                                ui.selectable_value(&mut crit.name_matching, NameMatch::Never, "Never");
                                ui.selectable_value(&mut crit.name_matching, NameMatch::AfterMemberMatching, "After member matching");
                            });
                        }
                        _ => {
                            let mut cu = cell_ui(ui, rect);
                            let text = match crit.manual_dialog {
                                ManualMatch::Never => "Never",
                                ManualMatch::ForUnmatchedObjects => "For unmatched objects",
                            };
                            cell_combo(&mut cu, ("po_cmp_manual", i), text, |ui| {
                                ui.selectable_value(&mut crit.manual_dialog, ManualMatch::Never, "Never");
                                ui.selectable_value(&mut crit.manual_dialog, ManualMatch::ForUnmatchedObjects, "For unmatched objects");
                            });
                        }
                    }
                    if crit != before {
                        c.set_criteria(crit);
                        changed = true;
                    }
                },
                &mut |_, _| {},
            );
            view.finish(ui.ctx(), "po_cmp_match_table", clicked);
            saved.end(ui);
        }
        ui.add_space(6.0);
        ui_kit::todo_checkbox(ui, &mut c.ignore_pcb_only_rules, "Ignore Rules Defined in PCB Only");
        changed
    }

    /// ECO Generation: one mode per modification type, and the designator push option.
    pub(super) fn po_eco(&mut self, ui: &mut egui::Ui, pi: usize) -> bool {
        let Some(p) = self.ws.projects.get_mut(pi) else { return false };
        let e = &mut p.options.eco;
        let mut changed = false;
        ui.label(bold_text("Modification Type Description"));
        ui.label(bold_text("\u{25b2} Modifications Associated with Components"));
        {
            use crate::ui_kit::table::{cell_combo, cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
            let defs = [
                ColumnDef::new("type", "Modification Type", true, 260.0),
                ColumnDef::new("mode", "Mode", true, 200.0),
            ];
            let mut saved = SavedColumns::load(ui.ctx(), "po_eco_table", &defs);
            let ids = saved.set.visible_ids(&defs);
            let view = ListOrder::new(ui.ctx(), "po_eco_table", &ids, EcoModType::ALL.len(), &["type", "mode"], |i, col| {
                let t = EcoModType::ALL[i];
                if col == "type" {
                    SortVal::Text(t.label().to_string())
                } else if e.generates(t) {
                    SortVal::Text("Generate Change Orders".to_string())
                } else {
                    SortVal::Text("Ignore Differences".to_string())
                }
            });
            let mut none = None;
            let mut clicked: Option<usize> = None;
            let table = view.apply(
                Table::new("po_eco_table", &[]).columns(&mut saved.set, &defs).not_selectable().max_body(330.0),
                &mut clicked,
            );
            table.show(
                ui,
                EcoModType::ALL.len(),
                &mut none,
                &mut |ui, n, col, rect, _| {
                    let i = view.data(n);
                    let t = EcoModType::ALL[i];
                    if ids[col].as_str() == "type" {
                        cell_text(ui, rect, t.label(), crate::ui_kit::pal::TEXT);
                        return;
                    }
                    let gen = e.generates(t);
                    let mut cu = cell_ui(ui, rect);
                    cell_combo(
                        &mut cu,
                        ("po_eco_mode", i),
                        if gen { "Generate Change Orders" } else { "Ignore Differences" },
                        |ui| {
                            if ui.selectable_label(gen, "Generate Change Orders").clicked() && !gen {
                                e.set_generates(t, true);
                                changed = true;
                            }
                            if ui.selectable_label(!gen, "Ignore Differences").clicked() && gen {
                                e.set_generates(t, false);
                                changed = true;
                            }
                        },
                    );
                },
                &mut |_, _| {},
            );
            view.finish(ui.ctx(), "po_eco_table", clicked);
            saved.end(ui);
        }
        ui.add_space(6.0);
        ui_kit::todo_checkbox(
            ui,
            &mut e.push_designators_to_annotation,
            "Push Component Designator Changes to Annotation File (if any)",
        );
        changed
    }

    /// Options: output and log folders, output options, netlist options, net scope, pin swapping,
    /// general and cross references, diff pair suffixes.
    pub(super) fn po_options(&mut self, ui: &mut egui::Ui, pi: usize) -> bool {
        // The folder of today: the output folder when the project sets none.
        let fallback = self.outjob_folder(pi);
        let Some(p) = self.ws.projects.get_mut(pi) else { return false };
        let o = &mut p.options.options;
        let mut changed = false;
        egui::ScrollArea::vertical().id_salt("po_opts").auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("po_opts_paths").num_columns(2).show(ui, |ui| {
                ui.label("Output Path");
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut o.output_path)
                            .desired_width(560.0)
                            .hint_text(fallback.display().to_string()),
                    )
                    .changed();
                ui.end_row();
                ui.label("ECO Log Path");
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut o.eco_log_path)
                            .desired_width(560.0)
                            .hint_text("Project Logs for the project"),
                    )
                    .changed();
                ui.end_row();
                ui.label("Schematic Template Location");
                changed |= ui.add(egui::TextEdit::singleline(&mut o.schematic_template).desired_width(560.0)).changed();
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.label(bold_text("Output Options"));
                    ui_kit::todo_checkbox(ui, &mut o.open_outputs_after_compile, "Open outputs after compile");
                    ui_kit::todo_checkbox(ui, &mut o.timestamp_folder, "Timestamp folder");
                    ui_kit::todo_checkbox(ui, &mut o.archive_project_document, "Archive project document");
                    ui_kit::todo_checkbox(ui, &mut o.separate_output_folders, "Use separate folder for each output type");
                    ui.add_space(6.0);
                    ui.label(bold_text("Netlist Options"));
                    ui_kit::todo_checkbox(ui, &mut o.allow_ports_name_nets, "Allow Ports to Name Nets");
                    ui_kit::todo_checkbox(ui, &mut o.allow_sheet_entries_name_nets, "Allow Sheet Entries to Name Nets");
                    ui_kit::todo_checkbox(ui, &mut o.allow_single_pin_nets, "Allow Single Pin Nets");
                    // Estimated: greyed out while the scope is Global
                    let scope_global = o.net_scope == NetScope::Global;
                    ui.add_enabled_ui(!scope_global, |ui| {
                        ui_kit::todo_checkbox(ui, &mut o.append_sheet_numbers_to_local_nets, "Append Sheet Numbers to Local Nets");
                    });
                    ui_kit::todo_checkbox(ui, &mut o.higher_level_names_priority, "Higher Level Names Take Priority");
                    ui_kit::todo_checkbox(ui, &mut o.power_port_names_priority, "Power Port Names Take Priority");
                });
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(bold_text("Net Identifier Scope"));
                        ui_kit::todo_mark(ui);
                    });
                    crate::ui_kit::combo(ui, "po_opts_scope", o.net_scope.label(), crate::ui_kit::ComboW::Medium, |ui| {
                        for &s in NetScope::ALL {
                            changed |= ui.selectable_value(&mut o.net_scope, s, s.label()).changed();
                        }
                    });
                    ui.add_space(6.0);
                    ui.label(bold_text("Allow Pin-Swapping Using These Methods"));
                    ui_kit::todo_checkbox(ui, &mut o.pin_swap_net_labels, "Adding / Removing Net-Labels");
                    ui_kit::todo_checkbox(ui, &mut o.pin_swap_schematic_pins, "Changing Schematic Pins");
                    ui.add_space(6.0);
                    ui.label(bold_text("General"));
                    ui_kit::todo_checkbox(ui, &mut o.auto_sheet_numbering, "Automatic Sheet Numbering");
                    ui_kit::todo_checkbox(ui, &mut o.auto_cross_references, "Automatic Cross References");
                    ui_kit::todo_checkbox(ui, &mut o.new_sheet_symbol_indexing, "New Indexing of Sheet Symbols");
                });
                ui.vertical(|ui| {
                    ui.label(bold_text("Cross References"));
                    egui::Grid::new("po_opts_xref").num_columns(2).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Sheet Style");
                            ui_kit::todo_mark(ui);
                        });
                        crate::ui_kit::combo(ui, "po_opts_sheet_style", o.sheet_ref_style.label(), crate::ui_kit::ComboW::Medium, |ui| {
                            for &s in SheetRefStyle::ALL {
                                changed |= ui.selectable_value(&mut o.sheet_ref_style, s, s.label()).changed();
                            }
                        });
                        ui.end_row();
                        ui.horizontal(|ui| {
                            ui.label("Location Style");
                            ui_kit::todo_mark(ui);
                        });
                        crate::ui_kit::combo(ui, "po_opts_loc_style", o.location_ref_style.label(), crate::ui_kit::ComboW::Medium, |ui| {
                            for &s in LocationRefStyle::ALL {
                                changed |= ui.selectable_value(&mut o.location_ref_style, s, s.label()).changed();
                            }
                        });
                        ui.end_row();
                    });
                    ui_kit::todo_checkbox(ui, &mut o.follow_preferences_xrefs, "Follow Cross References settings in Preferences");
                    ui.label("Display Cross References for:");
                    ui.horizontal(|ui| {
                        ui.label("Ports");
                        ui_kit::todo_mark(ui);
                        crate::ui_kit::combo(ui, "po_opts_port_refs", o.port_refs.label(), crate::ui_kit::ComboW::Medium, |ui| {
                            for &s in PortRefs::ALL {
                                changed |= ui.selectable_value(&mut o.port_refs, s, s.label()).changed();
                            }
                        });
                        ui_kit::todo_checkbox(ui, &mut o.offsheet_connector_refs, "Off-sheet Connectors");
                        ui_kit::todo_checkbox(ui, &mut o.sheet_entry_refs, "Sheet Entries");
                    });
                });
            });
            ui.add_space(6.0);
            ui.label(bold_text("Diff Pairs"));
            // Estimated: the rows are added and removed here
            {
                use crate::ui_kit::table::{cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
                let defs = [
                    ColumnDef::new("positive", "Positive Suffix", true, 150.0),
                    ColumnDef::new("negative", "Negative Suffix", true, 150.0),
                    ColumnDef::new("remove", "", true, 76.0),
                ];
                let mut saved = SavedColumns::load(ui.ctx(), "po_opts_diff_table", &defs);
                let ids = saved.set.visible_ids(&defs);
                let n = o.diff_pairs.len();
                let view = ListOrder::new(ui.ctx(), "po_opts_diff_table", &ids, n, &["positive", "negative"], |i, col| {
                    let d = &o.diff_pairs[i];
                    SortVal::Text(if col == "positive" { d.positive.clone() } else { d.negative.clone() })
                });
                let mut none = None;
                let mut drop = None;
                let mut clicked: Option<usize> = None;
                let table = view.apply(
                    Table::new("po_opts_diff_table", &[])
                        .columns(&mut saved.set, &defs)
                        .not_selectable()
                        .max_body(200.0),
                    &mut clicked,
                );
                table.show(
                    ui,
                    n,
                    &mut none,
                    &mut |ui, pos, col, rect, _| {
                        let i = view.data(pos);
                        let d = &mut o.diff_pairs[i];
                        let mut cu = cell_ui(ui, rect);
                        match ids[col].as_str() {
                            "positive" => {
                                let w = cu.available_width() - 4.0;
                                changed |= cu.add(egui::TextEdit::singleline(&mut d.positive).desired_width(w)).changed();
                            }
                            "negative" => {
                                let w = cu.available_width() - 4.0;
                                changed |= cu.add(egui::TextEdit::singleline(&mut d.negative).desired_width(w)).changed();
                            }
                            _ => {
                                if crate::ui_kit::small_bordered_button(&mut cu, "Remove").clicked() {
                                    drop = Some(i);
                                }
                            }
                        }
                    },
                    &mut |_, _| {},
                );
                view.finish(ui.ctx(), "po_opts_diff_table", clicked);
                saved.end(ui);
                if let Some(i) = drop {
                    o.diff_pairs.remove(i);
                    changed = true;
                }
            }
            if crate::ui_kit::fit_button(ui, "Add", &["Add"]).clicked() {
                o.diff_pairs.push(DiffSuffix {
                    positive: String::new(),
                    negative: String::new(),
                });
                changed = true;
            }
        });
        changed
    }

    /// Multi-Channel: room naming with a small preview of two banks, the level separator and the
    /// designator format.
    pub(super) fn po_multi_channel(&mut self, ui: &mut egui::Ui, pi: usize) -> bool {
        let Some(p) = self.ws.projects.get_mut(pi) else { return false };
        let m = &mut p.options.multi_channel;
        let mut changed = false;
        ui.label(bold_text("Room Naming"));
        egui::Grid::new("po_mc_room").num_columns(2).show(ui, |ui| {
            ui.label("Room Naming Style");
            crate::ui_kit::combo(ui, "po_mc_style", m.room_naming.label(), crate::ui_kit::ComboW::Medium, |ui| {
                for &s in RoomNaming::ALL {
                    changed |= ui.selectable_value(&mut m.room_naming, s, s.label()).changed();
                }
            });
            ui.end_row();
            ui.label("Level Separator for Paths");
            changed |= ui.add(egui::TextEdit::singleline(&mut m.level_separator).desired_width(60.0)).changed();
            ui.end_row();
        });
        ui.add_space(6.0);
        // Preview: two banks with two channels each, two components per channel (sample names).
        let banks: [(&str, [&str; 2]); 2] = [("Bank1", ["Ch1", "Ch2"]), ("Bank2", ["Ch3", "Ch4"])];
        let mut idx = 0;
        ui.horizontal(|ui| {
            for (bank, chans) in banks {
                ui.vertical(|ui| {
                    ui.set_width(220.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(200.0);
                        ui.vertical_centered(|ui| ui.label(bank));
                        for ch in chans {
                            idx += 1;
                            let room = m.room_naming.room_name(&m.level_separator, bank, ch, idx);
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.set_width(180.0);
                                ui.vertical_centered(|ui| ui.label(&room));
                                ui.horizontal(|ui| {
                                    for comp in ["U1", "U2"] {
                                        ui.label(egui::RichText::new(designator_for(&m.designator_format, comp, &room)).monospace());
                                    }
                                });
                            });
                        }
                    });
                });
            }
        });
        ui.add_space(10.0);
        ui.label(bold_text("Component Naming"));
        ui.horizontal(|ui| {
            ui.label("Designator Format");
            changed |= ui.add(egui::TextEdit::singleline(&mut m.designator_format).desired_width(260.0)).changed();
            crate::ui_kit::combo(ui, "po_mc_format", "", crate::ui_kit::ComboW::Medium, |ui| {
                for f in DESIGNATOR_FORMATS {
                    if ui.selectable_label(m.designator_format == f, f).clicked() {
                        m.designator_format = f.to_string();
                        changed = true;
                    }
                }
            });
        });
        changed
    }

    /// Parameters: the project's custom parameters, the same table as the Parameters pane (Add, Edit,
    /// Remove and Refresh above it; Name and Value typed in the cells).
    pub(super) fn po_parameters(&mut self, ui: &mut egui::Ui, pi: usize) -> bool {
        let Some(p) = self.ws.projects.get_mut(pi) else { return false };
        let id = egui::Id::new("popts_params_edit");
        let mut st: super::parameters_pane::ParamEdit = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
        let changed = super::parameters_pane::custom_table(
            ui,
            "po_par_table",
            &mut p.options.parameters,
            &mut st,
            super::parameters_pane::TableHeight::Fixed(240.0),
            true,
        );
        ui.ctx().data_mut(|d| d.insert_temp(id, st));
        changed
    }

    /// Device Sheets: the folders in search order, with Include Sub-folders, Move Up/Down, Add, Remove.
    pub(super) fn po_device_sheets(&mut self, ui: &mut egui::Ui, pi: usize) -> bool {
        let Some(p) = self.ws.projects.get_mut(pi) else { return false };
        let mut changed = false;
        let mut d = load_draft(ui, "devices");
        let dev = &mut p.options.device_sheets;
        {
            use crate::ui_kit::table::{cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
            let defs = [
                ColumnDef::new("path", "Device Sheet Folders", true, 360.0),
                ColumnDef::new("sub", "Include Sub-folders", true, 130.0).locked(),
            ];
            let mut saved = SavedColumns::load(ui.ctx(), "po_dev_table", &defs);
            let ids = saved.set.visible_ids(&defs);
            let n = dev.folders.len();
            let view = ListOrder::new(ui.ctx(), "po_dev_table", &ids, n, &["path"], |i, col| {
                let f = &dev.folders[i];
                if col == "path" {
                    SortVal::Text(f.path.clone())
                } else {
                    SortVal::Num(if f.include_sub_folders { 1.0 } else { 0.0 })
                }
            });
            let mut sel = view.display(d.sel.filter(|i| *i < n));
            let mut clicked: Option<usize> = None;
            let table = view.apply(Table::new("po_dev_table", &[]).columns(&mut saved.set, &defs).height(200.0), &mut clicked);
            table.show(
                ui,
                n,
                &mut sel,
                &mut |ui, pos, col, rect, on| {
                    let f = &mut dev.folders[view.data(pos)];
                    if ids[col].as_str() == "path" {
                        cell_text(ui, rect, &f.path, if on { Color32::WHITE } else { crate::ui_kit::pal::TEXT });
                    } else {
                        changed |= cell_ui(ui, rect).checkbox(&mut f.include_sub_folders, "").changed();
                    }
                },
                &mut |_, _| {},
            );
            view.finish(ui.ctx(), "po_dev_table", clicked);
            saved.end(ui);
            d.sel = sel.map(|s| view.data(s));
        }
        if dev.folders.is_empty() {
            ui.weak("No device sheet folders.");
        }
        ui.add_space(6.0);
        if d.mode == 1 {
            ui.horizontal(|ui| {
                ui.label("Folder");
                ui.add(egui::TextEdit::singleline(&mut d.value).desired_width(380.0));
                if crate::ui_kit::fit_button(ui, "OK", &["OK", "Cancel"]).clicked() {
                    match dev.add(&d.value) {
                        Ok(()) => {
                            changed = true;
                            d.mode = 0;
                            d.msg.clear();
                        }
                        Err(e) => d.msg = e,
                    }
                }
                if crate::ui_kit::fit_button(ui, "Cancel", &["OK", "Cancel"]).clicked() {
                    d.mode = 0;
                    d.msg.clear();
                }
            });
            err_text(ui, &d.msg);
        }
        let sel = d.sel.filter(|i| *i < dev.folders.len());
        ui.horizontal(|ui| {
            if crate::ui_kit::fit_button_enabled(
                ui,
                sel.is_some_and(|i| i > 0),
                "Move Up",
                &["Add...", "Remove...", "Edit...", "Refresh", "Move Up", "Move Down", "Remove"],
            )
            .clicked()
            {
                if let Some(i) = sel {
                    dev.move_row(i, true);
                    d.sel = Some(i - 1);
                    changed = true;
                }
            }
            if ui
                .add_enabled(sel.is_some_and(|i| i + 1 < dev.folders.len()), egui::Button::new("Move Down"))
                .clicked()
            {
                if let Some(i) = sel {
                    dev.move_row(i, false);
                    d.sel = Some(i + 1);
                    changed = true;
                }
            }
            if crate::ui_kit::fit_button(ui, "Add...", &["Add...", "Remove...", "Edit...", "Refresh", "Move Up", "Move Down", "Remove"]).clicked() {
                d.mode = 1;
                d.value.clear();
                d.msg.clear();
            }
            if crate::ui_kit::fit_button_enabled(
                ui,
                sel.is_some(),
                "Remove",
                &["Add...", "Remove...", "Edit...", "Refresh", "Move Up", "Move Down", "Remove"],
            )
            .clicked()
            {
                if let Some(i) = sel {
                    dev.folders.remove(i);
                    d.sel = None;
                    changed = true;
                }
            }
        });
        store_draft(ui, "devices", d);
        changed
    }
}
