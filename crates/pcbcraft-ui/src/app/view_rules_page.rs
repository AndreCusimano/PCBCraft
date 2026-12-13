//! The rule page of the rules editor: name, comment and id, the scope of the first (and second)
//! object, and the constraints of the rule's type. Edits go through `rules_apply`, one undo step each.

use super::view_rules::{kind_editor, len_drag, RulesViewSel};
use super::view_rules_tree::*;
use super::*;
use crate::model::{query_check, scope_as_query, RuleKind, RuleSet, Scope, MATRIX_COLS, MATRIX_ROWS};
use crate::units::Nm;
use std::cell::Cell;

/// Edits `orig` through `show`, keeping the draft in egui memory while a drag or typing goes on; returns
/// the new value when the edit ends (so a drag is one undo step).
fn drafted<T: Clone + PartialEq + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    key: egui::Id,
    orig: &T,
    show: impl FnOnce(&mut egui::Ui, &mut T, &Cell<bool>, &Cell<bool>),
) -> Option<T> {
    let mut draft: T = match ui.data(|d| d.get_temp::<(T, T)>(key)) {
        Some((o, d)) if o == *orig => d,
        _ => orig.clone(),
    };
    let touched = Cell::new(false);
    let done = Cell::new(false);
    show(ui, &mut draft, &touched, &done);
    if done.get() {
        ui.data_mut(|d| d.remove::<(T, T)>(key));
        return (draft != *orig).then_some(draft);
    }
    if touched.get() {
        ui.data_mut(|d| d.insert_temp(key, (orig.clone(), draft)));
    }
    None
}

fn len_field(ui: &mut egui::Ui, label: &str, v: &mut Nm, mm: bool, t: &Cell<bool>, d: &Cell<bool>) {
    ui.label(label);
    let r = len_drag(ui, v, mm);
    t.set(t.get() | r.changed());
    d.set(d.get() | r.drag_stopped() | (r.changed() && !r.dragged()));
}

/// A text field that keeps its typing in egui memory until it loses focus; returns the text when committed.
fn buffered(ui: &mut egui::Ui, key: egui::Id, shown: &str, multiline: bool, width: f32) -> Option<String> {
    let mut buf: String = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| shown.to_string());
    let resp = if multiline {
        ui.add(
            egui::TextEdit::multiline(&mut buf)
                .font(egui::TextStyle::Monospace)
                .desired_rows(3)
                .desired_width(width),
        )
    } else {
        ui.add(egui::TextEdit::singleline(&mut buf).desired_width(width))
    };
    let out = (resp.lost_focus() && buf != shown).then(|| buf.clone());
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(key, buf));
    } else {
        ui.data_mut(|d| d.remove::<String>(key));
    }
    out
}

/// Picks the kind and value of a scope; returns the new scope when it changed.
fn scope_editor(ui: &mut egui::Ui, salt: egui::Id, scope: &Scope, layers: &[Layer], status: &mut String) -> Option<Scope> {
    let cur = scope_kind(scope);
    let mut out = None;
    ui.horizontal_top(|ui| {
        let mut kind = cur;
        crate::ui_kit::combo(
            ui,
            salt.with("kind"),
            SCOPE_KINDS.iter().find(|k| k.0 == cur).map_or("", |k| k.1),
            crate::ui_kit::ComboW::Small,
            |ui| {
                for (k, name) in SCOPE_KINDS {
                    ui.selectable_value(&mut kind, k, name);
                }
            },
        );
        if kind != cur {
            let value = match kind {
                ScopeKind::Query => scope_as_query(scope),
                ScopeKind::Layer => Layer::Top.name(),
                ScopeKind::All => String::new(),
                _ if cur == ScopeKind::Query || cur == ScopeKind::Layer => String::new(),
                _ => scope_value(scope),
            };
            out = make_scope(kind, &value).ok();
            return;
        }
        match cur {
            ScopeKind::All => {}
            ScopeKind::Layer => {
                let mut l = if let Scope::Layer(l) = scope { *l } else { Layer::Top };
                let before = l;
                crate::ui_kit::combo(ui, salt.with("layer"), l.name(), crate::ui_kit::ComboW::Medium, |ui| {
                    for o in layers {
                        ui.selectable_value(&mut l, *o, o.name());
                    }
                });
                if l != before {
                    out = Some(Scope::Layer(l));
                }
            }
            ScopeKind::Query => {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        // Estimated: the helper and builder dialogs
                        ui.add_enabled(false, egui::Button::new("Query Helper ..."));
                        ui.add_enabled(false, egui::Button::new("Query Builder ..."));
                    });
                    if let Some(text) = buffered(ui, salt.with("query"), &scope_value(scope), true, 460.0) {
                        match query_check(&text) {
                            Ok(_) => out = Some(Scope::Query(text)),
                            Err(e) => *status = format!("Query not changed: {e}"),
                        }
                    }
                });
            }
            _ => {
                if let Some(text) = buffered(ui, salt.with("value"), &scope_value(scope), false, 200.0) {
                    out = make_scope(cur, &text).ok();
                }
            }
        }
    });
    out
}

fn band(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(ui_kit::bold_text(title));
    ui.separator();
}

impl WorkbenchApp {
    /// Copper layers of the project's first board (Top and Bottom when it has none).
    fn rules_layers(&self, id: u64) -> Vec<Layer> {
        let pi = crate::project::rules_doc::project_of(&self.ws, id);
        let l = pi.and_then(|pi| {
            self.ws.projects[pi].docs.iter().find_map(|d| {
                if let DocKind::Pcb(p) = &d.kind {
                    Some(p.stackup.copper_layers())
                } else {
                    None
                }
            })
        });
        l.filter(|l| !l.is_empty()).unwrap_or_else(|| vec![Layer::Top, Layer::Bottom])
    }

    /// Draws the page of rule `name`. Returns true when the rule set changed.
    pub(super) fn rules_page(&mut self, ui: &mut egui::Ui, id: u64, rs: &RuleSet, name: &str, sel: &mut RulesViewSel) -> bool {
        let Some(rule) = rs.get(name) else { return false };
        let mm = self.units_mm;
        let layers = self.rules_layers(id);
        let kn = rule.kind.kind_name();
        let pair = PAIR_KINDS.contains(&kn);
        let mut changed = false;
        let n = name.to_string();
        let salt = egui::Id::new(("rules_page", id, name));

        ui.horizontal(|ui| {
            ui.label(ui_kit::bold_text(kind_title(kn)));
            ui.label(format!("Priority {}", rule.priority));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Name");
            let focus_key = salt.with("name");
            let mut buf: String = ui.data(|d| d.get_temp::<String>(focus_key)).unwrap_or_else(|| n.clone());
            let resp = ui.add(egui::TextEdit::singleline(&mut buf).desired_width(160.0));
            if std::mem::take(&mut sel.rename) {
                resp.request_focus();
            }
            if resp.has_focus() {
                ui.data_mut(|d| d.insert_temp(focus_key, buf.clone()));
            } else {
                ui.data_mut(|d| d.remove::<String>(focus_key));
            }
            if resp.lost_focus() && buf.trim() != n {
                let new = buf.trim().to_string();
                if self.rules_apply(id, |rs| rs.rename(&n, &new)) {
                    changed = true;
                    sel.node = Node::Rule(new);
                }
            }
            ui.label("Comment");
            if let Some(text) = buffered(ui, salt.with("comment"), rs.comment(name), false, 200.0) {
                changed |= self.rules_apply(id, |rs| {
                    rs.note_mut(&n).comment = text;
                    Ok(())
                });
            }
            ui.label("Unique ID");
            ui.label(egui::RichText::new(rs.rule_id(name)).monospace());
            if crate::ui_kit::fit_button(ui, "Test Queries", &["Test Queries"]).clicked() {
                let mut msgs = vec![];
                for (label, s) in [("First object", &rule.scope), ("Second object", &rule.scope2)] {
                    if label == "Second object" && !pair {
                        continue;
                    }
                    match query_check(&scope_as_query(s)) {
                        Ok(m) => msgs.push(format!("{label}: {m}")),
                        Err(e) => msgs.push(format!("{label}: {e}")),
                    }
                }
                sel.test_msg = Some(msgs.join("  "));
            }
        });
        if let Some(m) = &sel.test_msg {
            ui.label(egui::RichText::new(m.as_str()).weak());
        }

        band(ui, if pair { "Where The First Object Matches" } else { "Where The Object Matches" });
        let mut status = String::new();
        if let Some(s) = scope_editor(ui, salt.with("s1"), &rule.scope, &layers, &mut status) {
            changed |= self.rules_apply(id, |rs| {
                rs.rules.iter_mut().find(|r| r.name == n).ok_or("No such rule")?.scope = s;
                Ok(())
            });
        }
        if pair {
            band(ui, "Where The Second Object Matches");
            if let Some(s) = scope_editor(ui, salt.with("s2"), &rule.scope2, &layers, &mut status) {
                changed |= self.rules_apply(id, |rs| {
                    rs.rules.iter_mut().find(|r| r.name == n).ok_or("No such rule")?.scope2 = s;
                    Ok(())
                });
            }
        }
        if !status.is_empty() {
            self.status = status;
        }

        band(ui, "Constraints");
        let key = salt.with("kind");
        let new_kind: Option<RuleKind> = match &rule.kind {
            RuleKind::Clearance { .. } => self.rules_clearance_page(ui, id, rs, name, &rule.kind, mm, key, &mut changed),
            RuleKind::Width { .. } => drafted(ui, key, &rule.kind, |ui, k, t, d| {
                let RuleKind::Width { min, preferred, max } = k else { return };
                ui.horizontal_wrapped(|ui| {
                    len_field(ui, "Min Width", min, mm, t, d);
                    len_field(ui, "Preferred Width", preferred, mm, t, d);
                    len_field(ui, "Max Width", max, mm, t, d);
                });
                ui.horizontal(|ui| {
                    ui.add_enabled(false, egui::RadioButton::new(true, "Check Tracks/Arcs Min/Max Width Individually"));
                    // Estimated: not stored by the model
                    ui.add_enabled(false, egui::RadioButton::new(false, "Check Min/Max Width for Physically Connected Copper"));
                });
                ui.add_enabled(false, egui::Checkbox::new(&mut false, "Use Impedance Profile"));
                ui.add_space(4.0);
                {
                    use crate::ui_kit::table::{cell_text, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
                    let defs = [
                        ColumnDef::new("min", "Min Width", true, 110.0),
                        ColumnDef::new("preferred", "Preferred Width", true, 130.0),
                        ColumnDef::new("max", "Max Width", true, 110.0),
                        ColumnDef::new("layer", "Layer Name", true, 150.0),
                    ];
                    let tid = format!("rules_width_layers_{id}");
                    // The arrangement is shared by every one of these tables (one saved entry).
                    let mut saved = SavedColumns::load(ui.ctx(), "rules_width_layers", &defs);
                    let ids = saved.set.visible_ids(&defs);
                    let view = ListOrder::new(ui.ctx(), &tid, &ids, layers.len(), &["min", "preferred", "max", "layer"], |i, col| match col {
                        "min" => SortVal::Num((*min).mm64()),
                        "preferred" => SortVal::Num((*preferred).mm64()),
                        "max" => SortVal::Num((*max).mm64()),
                        _ => SortVal::Text(layers[i].name()),
                    });
                    let mut none = None;
                    let mut clicked: Option<usize> = None;
                    let table = view.apply(
                        Table::new(&tid, &[]).columns(&mut saved.set, &defs).not_selectable().max_body(220.0),
                        &mut clicked,
                    );
                    table.show(
                        ui,
                        layers.len(),
                        &mut none,
                        &mut |ui, pos, col, rect, _| {
                            let i = view.data(pos);
                            let text = match ids[col].as_str() {
                                "min" => fmt_mm(*min),
                                "preferred" => fmt_mm(*preferred),
                                "max" => fmt_mm(*max),
                                _ => format!("{} - {}", i + 1, layers[i].name()),
                            };
                            cell_text(ui, rect, &text, ui_kit::pal::TEXT);
                        },
                        &mut |_, _| {},
                    );
                    view.finish(ui.ctx(), &tid, clicked);
                    saved.end(ui);
                }
                ui.label(egui::RichText::new("The values apply to every layer.").weak());
            }),
            RuleKind::PourConnect { .. } => drafted(ui, key, &rule.kind, |ui, k, t, d| {
                let RuleKind::PourConnect {
                    thermal,
                    spoke_width,
                    air_gap,
                    spokes,
                } = k
                else {
                    return;
                };
                let adv_key = salt.with("adv");
                let mut adv: bool = ui.data(|d| d.get_temp(adv_key)).unwrap_or(false);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut adv, false, "Simple");
                    ui.radio_value(&mut adv, true, "Advanced");
                });
                ui.data_mut(|d| d.insert_temp(adv_key, adv));
                let panels: &[&str] = if adv {
                    &["Through Hole Pad Connection", "SMD Pad Connection", "Via Connection"]
                } else {
                    &["Pad and Via Connection"]
                };
                ui.horizontal_top(|ui| {
                    for title in panels {
                        ui.group(|ui| {
                            ui.vertical(|ui| {
                                ui.label(ui_kit::bold_text(*title));
                                ui.horizontal(|ui| {
                                    ui.label("Connect Style");
                                    let before = *thermal;
                                    crate::ui_kit::combo(
                                        ui,
                                        (salt, title),
                                        if *thermal { "Relief Connect" } else { "Direct Connect" },
                                        crate::ui_kit::ComboW::Medium,
                                        |ui| {
                                            ui.selectable_value(thermal, true, "Relief Connect");
                                            ui.selectable_value(thermal, false, "Direct Connect");
                                        },
                                    );
                                    if *thermal != before {
                                        t.set(true);
                                        d.set(true);
                                    }
                                });
                                if *thermal {
                                    ui.horizontal(|ui| len_field(ui, "Air Gap Width", air_gap, mm, t, d));
                                    ui.horizontal(|ui| len_field(ui, "Conductor Width", spoke_width, mm, t, d));
                                    ui.horizontal(|ui| {
                                        ui.label("Conductors");
                                        for c in [2u8, 4] {
                                            if ui.radio_value(spokes, c, c.to_string()).changed() {
                                                t.set(true);
                                                d.set(true);
                                            }
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label("Rotation");
                                        ui.add_enabled(false, egui::Button::new("90 Angle"));
                                    });
                                }
                            });
                        });
                    }
                });
                if adv {
                    ui.label(egui::RichText::new("The three connections share these values for now.").weak());
                }
            }),
            RuleKind::MatchedLength { .. } => drafted(ui, key, &rule.kind, |ui, k, t, d| {
                let RuleKind::MatchedLength { tolerance } = k else { return };
                ui.horizontal(|ui| {
                    ui.add_enabled(false, egui::RadioButton::new(true, "Length Units"));
                    // Estimated: delay units are not modelled
                    ui.add_enabled(false, egui::RadioButton::new(false, "Delay Units"));
                });
                ui.horizontal(|ui| len_field(ui, "Tolerance", tolerance, mm, t, d));
                ui.horizontal(|ui| {
                    ui.label("Source target");
                    ui.add_enabled(false, egui::Button::new("Not defined"));
                });
                ui.horizontal(|ui| {
                    ui.add_enabled(false, egui::RadioButton::new(true, "Group Matched Lengths"));
                    ui.add_enabled(false, egui::RadioButton::new(false, "Within Differential Pair Length"));
                });
                ui.add_enabled(false, egui::Checkbox::new(&mut false, "Dynamic Phase Matching"));
            }),
            RuleKind::UnroutedNet => {
                ui.label("Reports every net whose pads are not all connected by copper. No values.");
                None
            }
            other => kind_editor(ui, key, other, mm),
        };
        if let Some(k) = new_kind {
            changed |= self.rules_apply(id, |rs| {
                rs.rules.iter_mut().find(|r| r.name == n).ok_or("No such rule")?.kind = k;
                Ok(())
            });
        }
        changed
    }

    /// The Clearance constraints: net scope, minimum, simple / advanced matrix. Returns a changed kind.
    #[allow(clippy::too_many_arguments)]
    fn rules_clearance_page(
        &mut self,
        ui: &mut egui::Ui,
        id: u64,
        rs: &RuleSet,
        name: &str,
        kind: &RuleKind,
        mm: bool,
        key: egui::Id,
        changed: &mut bool,
    ) -> Option<RuleKind> {
        let n = name.to_string();
        let advanced = rs.notes.get(name).is_some_and(|x| x.matrix_advanced);
        // Estimated: the net scope choice is fixed here
        ui.label(egui::RichText::new("Different Nets Only").color(ui_kit::pal::ACCENT));
        let new = drafted(ui, key, kind, |ui, k, t, d| {
            let RuleKind::Clearance { min } = k else { return };
            ui.horizontal(|ui| len_field(ui, "Minimum Clearance", min, mm, t, d));
            ui.add_enabled(false, egui::Checkbox::new(&mut false, "Ignore Pad to Pad clearances within a footprint"));
        });
        let mut adv = advanced;
        ui.horizontal(|ui| {
            ui.radio_value(&mut adv, false, "Simple");
            ui.radio_value(&mut adv, true, "Advanced");
        });
        if adv != advanced {
            *changed |= self.rules_apply(id, |rs| {
                rs.note_mut(&n).matrix_advanced = adv;
                Ok(())
            });
        }
        if advanced {
            let RuleKind::Clearance { min } = kind else { return new };
            let cur: Vec<Vec<Nm>> = match rs.notes.get(name) {
                Some(x) if x.matrix.len() == MATRIX_ROWS.len() && x.matrix.iter().all(|r| r.len() == MATRIX_COLS.len()) => x.matrix.clone(),
                _ => vec![vec![*min; MATRIX_COLS.len()]; MATRIX_ROWS.len()],
            };
            let edited = drafted(ui, key.with("matrix"), &cur, |ui, m, t, d| {
                use crate::ui_kit::table::{cell_text, cell_ui, ColumnDef, SavedColumns, Table};
                // The row labels, then one column "m<j>" per matrix column j (its title is the column's name).
                let mut defs = vec![ColumnDef::new("row", "", true, 120.0)];
                for (j, c) in MATRIX_COLS.iter().enumerate() {
                    defs.push(ColumnDef::new(format!("m{j}"), c.to_string(), true, 100.0));
                }
                let tid = format!("rules_matrix_{id}");
                // The arrangement is shared by every one of these tables (one saved entry).
                let mut saved = SavedColumns::load(ui.ctx(), "rules_matrix", &defs);
                let ids = saved.set.visible_ids(&defs);
                let mut none = None;
                Table::new(&tid, &[]).columns(&mut saved.set, &defs).not_selectable().show(
                    ui,
                    MATRIX_ROWS.len(),
                    &mut none,
                    &mut |ui, i, col, rect, _| {
                        if ids[col].as_str() == "row" {
                            cell_text(ui, rect, MATRIX_ROWS[i], ui_kit::pal::TEXT);
                            return;
                        }
                        let Some(j) = ids[col].strip_prefix('m').and_then(|s| s.parse::<usize>().ok()) else {
                            return;
                        };
                        if j <= i {
                            let mut v = m[i][j].mm64();
                            let r = cell_ui(ui, rect).add(egui::DragValue::new(&mut v).speed(0.005).range(0.0..=1000.0).fixed_decimals(3));
                            if r.changed() {
                                m[i][j] = Nm::from_mm(v);
                                t.set(true);
                            }
                            d.set(d.get() | r.drag_stopped() | (r.changed() && !r.dragged()));
                        }
                    },
                    &mut |_, _| {},
                );
                saved.end(ui);
            });
            if let Some(m) = edited {
                *changed |= self.rules_apply(id, |rs| {
                    rs.note_mut(&n).matrix = m;
                    Ok(())
                });
            }
            ui.label(egui::RichText::new("Clearance to board cutouts uses the larger of the Region row and the Board Outline Clearance rule. The matrix is stored with the rule; the design rule check still uses the Minimum Clearance.").weak());
        }
        new
    }
}
