//! Design > Rule Wizard... (also the Rule Wizard button of the rules editor): a five-step dialog that
//! adds one rule to the rule set of the active board (or rules document) in one undo step. The steps:
//! rule type, name and comment, the scope of the first (and second) object, the values, and the place
//! among the rules of its type. The rule logic is in `model/rule_wizard.rs`; the scope and value
//! editors are the rules editor's own (`view_rules_tree`, `view_rules::kind_editor`).

use super::dialogs::DlgWin;
use super::dlg_teardrops::{group_head, hint};
use super::view_rules::kind_editor;
use super::view_rules_tree::{attributes, kind_title, make_scope, scope_kind, scope_value, ScopeKind, CATEGORIES, SCOPE_KINDS};
use super::*;
use crate::model::rule_wizard::{build_rule, default_name, describe, insert_rule, same_kind_rules, takes_second_scope, WizardRule, WIZARD_KINDS};
use crate::model::{default_kind, scope_as_query, Layer, Rule, RuleKind, RuleSet, Scope};
use crate::project::rules_doc;

/// Step titles, in order.
const STEPS: [&str; 5] = ["Rule type", "Name and comment", "Scope", "Values", "Priority"];

/// The choices of the scope combos: the rules editor's scope kinds without the custom query.
fn wizard_scope_kinds() -> impl Iterator<Item = (ScopeKind, &'static str)> {
    SCOPE_KINDS
        .into_iter()
        .filter(|(k, _)| !matches!(k, ScopeKind::Query | ScopeKind::ComponentClass))
}

/// The objects of the board the scope combos offer (nets, classes, layers, components, footprints).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WizardLists {
    pub nets: Vec<String>,
    pub classes: Vec<String>,
    pub layers: Vec<Layer>,
    pub components: Vec<String>,
    pub footprints: Vec<String>,
}

impl WizardLists {
    fn of_board(b: &crate::model::Pcb) -> WizardLists {
        fn sorted(mut v: Vec<String>) -> Vec<String> {
            v.retain(|s| !s.is_empty());
            v.sort_by_key(|s| s.to_lowercase());
            v.dedup();
            v
        }
        let layers = b.stackup.copper_layers();
        WizardLists {
            nets: sorted(b.nets.iter().map(|n| n.name.clone()).collect()),
            classes: sorted(b.net_classes.iter().map(|c| c.name.clone()).collect()),
            layers: if layers.is_empty() { vec![Layer::Top, Layer::Bottom] } else { layers },
            components: sorted(b.footprints.iter().map(|f| f.designator.clone()).collect()),
            footprints: sorted(b.footprints.iter().map(|f| f.footprint.clone()).collect()),
        }
    }

    /// The values a scope kind can take on this board.
    fn choices(&self, kind: ScopeKind) -> Vec<String> {
        match kind {
            ScopeKind::Net => self.nets.clone(),
            ScopeKind::NetClass => self.classes.clone(),
            ScopeKind::Layer => self.layers.iter().map(|l| l.name()).collect(),
            ScopeKind::Component => self.components.clone(),
            ScopeKind::Footprint => self.footprints.clone(),
            _ => vec![],
        }
    }
}

/// The state of one run of the wizard (kept in `Dialog::RuleWizard`).
#[derive(Clone, Debug)]
pub struct RuleWizard {
    /// The document the rule is added to: a board (its linked rules document, if any) or a rules document.
    pub target: u64,
    /// The rule set as it was when the wizard opened (names and priorities of the rules of the type).
    pub rs: RuleSet,
    pub lists: WizardLists,
    pub step: usize,
    pub kind: String,
    pub name: String,
    pub comment: String,
    pub scope: Scope,
    pub scope2: Scope,
    pub value: RuleKind,
    /// Index among the rules of the type: 0 = highest priority, `n` = after the last one.
    pub position: usize,
    pub open_editor: bool,
}

impl RuleWizard {
    fn new(target: u64, rs: RuleSet, lists: WizardLists) -> RuleWizard {
        let kind = "Clearance".to_string();
        RuleWizard {
            target,
            name: default_name(&rs, &kind),
            value: default_kind(&kind).unwrap_or(RuleKind::UnroutedNet),
            rs,
            lists,
            step: 0,
            kind,
            comment: String::new(),
            scope: Scope::All,
            scope2: Scope::All,
            position: 0,
            open_editor: false,
        }
    }

    /// The rule the answers make, or the reason it cannot be made yet.
    fn rule(&self) -> Result<Rule, String> {
        let w = WizardRule {
            kind: self.value.clone(),
            name: self.name.clone(),
            comment: self.comment.clone(),
            scope: self.scope.clone(),
            scope2: self.scope2.clone(),
        };
        build_rule(&self.rs, &w)
    }

    /// Picks a rule type: its default values, its default name, and scopes back to All.
    fn set_kind(&mut self, kind: &str) {
        if kind == self.kind {
            return;
        }
        self.kind = kind.to_string();
        self.value = default_kind(kind).unwrap_or(RuleKind::UnroutedNet);
        self.name = default_name(&self.rs, kind);
        self.scope = Scope::All;
        self.scope2 = Scope::All;
        self.position = 0;
    }
}

/// One scope of the Scope step: the kind combo and the value combo, filled from the board.
fn scope_row(ui: &mut egui::Ui, salt: egui::Id, scope: &mut Scope, lists: &WizardLists) {
    let cur = scope_kind(scope);
    let cur_label = wizard_scope_kinds().find(|(k, _)| *k == cur).map_or("All", |k| k.1);
    let mut kind = cur;
    ui.horizontal(|ui| {
        crate::ui_kit::combo(ui, salt.with("kind"), cur_label, crate::ui_kit::ComboW::Medium, |ui| {
            for (k, name) in wizard_scope_kinds() {
                ui.selectable_value(&mut kind, k, name);
            }
        });
        if kind != cur {
            let first = lists.choices(kind).into_iter().next().unwrap_or_default();
            *scope = make_scope(kind, &first).unwrap_or(Scope::All);
            return;
        }
        if cur == ScopeKind::All {
            return;
        }
        let choices = lists.choices(cur);
        let mut value = scope_value(scope);
        let shown = if value.is_empty() { "(none)".to_string() } else { value.clone() };
        let before = value.clone();
        crate::ui_kit::combo(ui, salt.with("value"), shown, crate::ui_kit::ComboW::Medium, |ui| {
            for c in &choices {
                ui.selectable_value(&mut value, c.clone(), c.as_str());
            }
        });
        if value != before {
            if let Ok(s) = make_scope(cur, &value) {
                *scope = s;
            }
        }
        if choices.is_empty() {
            hint(ui, "The board has none of these.");
        }
    });
}

impl WorkbenchApp {
    /// Design > Rule Wizard...: opens the wizard on the active board or rules document.
    pub(super) fn open_rule_wizard(&mut self) {
        self.open_rule_wizard_at(0);
    }

    /// The wizard on the active document, starting at `step` (0-based).
    pub(super) fn open_rule_wizard_at(&mut self, step: usize) {
        let Some(id) = self.active else {
            self.status = "Open a PCB or a rules document first".into();
            return;
        };
        let Some(pi) = rules_doc::project_of(&self.ws, id) else {
            return;
        };
        let p = &self.ws.projects[pi];
        let rs = match rules_doc::rules_of(p, id) {
            Some(rs) => rs.clone(),
            None => match rules_doc::effective(p, id) {
                Ok(rs) => rs.clone(),
                Err(e) => {
                    self.status = e;
                    return;
                }
            },
        };
        // The lists come from the board the document belongs to (the project's first board for a rules document).
        let board = rules_doc::board_of(p, id).or_else(|| p.docs.iter().find_map(|d| rules_doc::board_of(p, d.id)));
        let lists = board.map(WizardLists::of_board).unwrap_or_default();
        let mut w = RuleWizard::new(id, rs, lists);
        w.step = step.min(STEPS.len() - 1);
        self.dialog = Some(Dialog::RuleWizard(Box::new(w)));
    }

    pub(super) fn rule_wizard_ui(&mut self, ctx: &egui::Context, dialog: &mut Dialog) -> bool {
        let Dialog::RuleWizard(w) = dialog else {
            return true;
        };
        let shot = self.shot_path.is_some();
        let mm = self.units_mm;
        let mut keep = true;
        let mut back = false;
        let mut next = false;
        let mut finish = false;
        let key = egui::Id::new(("rule_wizard_values", w.target));
        DlgWin::new("Rule Wizard", shot).size([680.0, 520.0]).min_size([600.0, 460.0]).show(ctx, |ui| {
            ui.label(ui_kit::bold_text(format!("Step {} of {}: {}", w.step + 1, STEPS.len(), STEPS[w.step])));
            ui.add_space(4.0);
            match w.step {
                0 => step_kind(ui, w),
                1 => step_name(ui, w),
                2 => step_scope(ui, w),
                3 => step_values(ui, w, mm, key),
                _ => step_priority(ui, w),
            }
            ui.add_space(6.0);
            let problem = w.rule().err();
            if let Some(p) = &problem {
                ui.label(egui::RichText::new(p.as_str()).color(egui::Color32::from_rgb(0xe0, 0x7a, 0x7a)));
            }
            let group = ["Back", "Next", "Finish", "Cancel"];
            ui_kit::dialog_buttons(ui, |ui| {
                ui_kit::dialog_right(ui, |ui| {
                    if ui_kit::fit_button_enabled(ui, true, "Cancel", &group).clicked() {
                        keep = false;
                    }
                    if ui_kit::fit_button_enabled(ui, problem.is_none(), "Finish", &group).clicked() {
                        finish = true;
                    }
                    if ui_kit::fit_button_enabled(ui, w.step + 1 < STEPS.len(), "Next", &group).clicked() {
                        next = true;
                    }
                    if ui_kit::fit_button_enabled(ui, w.step > 0, "Back", &group).clicked() {
                        back = true;
                    }
                });
            });
        });
        if back {
            w.step = w.step.saturating_sub(1);
        }
        if next {
            w.step = (w.step + 1).min(STEPS.len() - 1);
        }
        if finish {
            match w.rule() {
                Ok(rule) => {
                    let name = rule.name.clone();
                    let (target, pos) = (w.target, w.position);
                    let open = w.open_editor;
                    if self.rules_apply(target, |rs| insert_rule(rs, rule, pos).map(|_| ())) {
                        self.status = format!("Added rule {name}");
                        keep = false;
                        if open {
                            self.open_rules_editor();
                        }
                    }
                }
                Err(e) => self.status = e,
            }
        }
        keep
    }
}

fn step_kind(ui: &mut egui::Ui, w: &mut RuleWizard) {
    hint(ui, "Pick the type of rule. The rule checks the objects its scope selects against its values.");
    ui.add_space(4.0);
    let mut pick: Option<&str> = None;
    egui::ScrollArea::vertical()
        .id_salt("rule_wizard_kinds")
        .max_height(380.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (cat, kinds) in CATEGORIES.iter() {
                if kinds.is_empty() {
                    continue;
                }
                group_head(ui, cat);
                egui::Grid::new(("rule_wizard_grid", *cat)).num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                    for k in WIZARD_KINDS.iter().filter(|k| kinds.contains(k)) {
                        let selected = w.kind == *k;
                        if ui.add_sized([230.0, 20.0], egui::SelectableLabel::new(selected, kind_title(k))).clicked() {
                            pick = Some(k);
                        }
                        ui.label(egui::RichText::new(describe(k)).color(ui_kit::pal::WEAK));
                        ui.end_row();
                    }
                });
            }
        });
    if let Some(k) = pick {
        w.set_kind(k);
    }
}

fn step_name(ui: &mut egui::Ui, w: &mut RuleWizard) {
    ui_kit::prop_row(ui, "Rule type", |ui| ui.label(kind_title(&w.kind)));
    ui_kit::prop_row(ui, "Name", |ui| ui.add(egui::TextEdit::singleline(&mut w.name).desired_width(240.0)));
    ui_kit::prop_row(ui, "Comment", |ui| ui.add(egui::TextEdit::singleline(&mut w.comment).desired_width(360.0)));
    ui.add_space(6.0);
    hint(ui, "The name is unique in the rule set. The default is the type and a number.");
    if w.rs.get(w.name.trim()).is_some() {
        ui.label(egui::RichText::new(format!("A rule called '{}' already exists.", w.name.trim())).color(egui::Color32::from_rgb(0xe0, 0x7a, 0x7a)));
    }
}

fn step_scope(ui: &mut egui::Ui, w: &mut RuleWizard) {
    let pair = takes_second_scope(&w.kind);
    group_head(ui, if pair { "Where the first object matches" } else { "Where the object matches" });
    scope_row(ui, egui::Id::new(("rule_wizard_s1", w.target)), &mut w.scope, &w.lists);
    if pair {
        ui.add_space(6.0);
        group_head(ui, "Where the second object matches");
        scope_row(ui, egui::Id::new(("rule_wizard_s2", w.target)), &mut w.scope2, &w.lists);
    }
    ui.add_space(8.0);
    group_head(ui, "Query");
    ui.label(egui::RichText::new(scope_as_query(&w.scope)).monospace());
    if pair {
        ui.label(egui::RichText::new(scope_as_query(&w.scope2)).monospace());
    }
    hint(ui, "The same scope text the rules editor shows.");
}

fn step_values(ui: &mut egui::Ui, w: &mut RuleWizard, mm: bool, key: egui::Id) {
    hint(
        ui,
        if mm {
            "Values in mm, as the rules editor shows them."
        } else {
            "Values in mil, as the rules editor shows them."
        },
    );
    ui.add_space(4.0);
    if let Some(k) = kind_editor(ui, key, &w.value, mm) {
        w.value = k;
    }
    if matches!(w.value, RuleKind::UnroutedNet) {
        hint(ui, "This type has no values.");
    }
    ui.add_space(6.0);
}

fn step_priority(ui: &mut egui::Ui, w: &mut RuleWizard) {
    let rows: Vec<String> = same_kind_rules(&w.rs, &w.kind)
        .into_iter()
        .map(|r| format!("{}   {}   {}   {}", r.priority, r.name, scope_as_query(&r.scope), attributes(&r.kind)))
        .collect();
    let n = rows.len();
    hint(ui, "Rules of this type in priority order: 1 is checked first. Pick where the new rule goes.");
    ui.add_space(4.0);
    let name = w.name.trim().to_string();
    egui::ScrollArea::vertical()
        .id_salt("rule_wizard_prio")
        .max_height(300.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for k in 0..=n {
                let label = if k == 0 {
                    "Highest priority".to_string()
                } else if k == n {
                    "Lowest priority".to_string()
                } else {
                    format!("Priority {}", k + 1)
                };
                ui.horizontal(|ui| {
                    ui.radio_value(&mut w.position, k, label);
                    if w.position == k {
                        ui.label(egui::RichText::new(format!("new rule: {name}")).color(ui_kit::pal::ACCENT).strong());
                    }
                });
                if let Some(row) = rows.get(k) {
                    ui.label(egui::RichText::new(format!("    {row}")).color(ui_kit::pal::WEAK));
                }
            }
        });
    ui.add_space(6.0);
    ui.checkbox(&mut w.open_editor, "Open the rules editor after Finish");
}
