//! Variant section of a schematic component's Properties: the State of the component in the project's active
//! variant (Fitted, Not Fitted or Alternate Part) and, for Alternate Part, the component it is swapped for. The
//! variant's data is in the project (`model::variant`); the form asks the app to write a change
//! (`SheetState::variant_fit_req`, `variant_alt_req`) and the app reads the active variant each frame
//! (`variant_not_fitted`, `variant_alternates`). The BOM and ECO do not use the alternate yet.

use super::props_part::common;
use super::SheetState;
use crate::ui_kit;
use crate::ui_kit::mixed::MixedChoice;
use eframe::egui::{self, Ui};

/// The State of one component in a variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VState {
    Fitted,
    NotFitted,
    Alternate,
}

/// The State of a component: an Alternate Part when it has one, else Fitted or Not Fitted.
pub fn state_of(fitted: bool, alternate: Option<&str>) -> VState {
    match (alternate, fitted) {
        (Some(_), _) => VState::Alternate,
        (None, true) => VState::Fitted,
        (None, false) => VState::NotFitted,
    }
}

/// The State of each designator, given the variant's not-fitted list and its alternates (designator, name).
pub fn states_of(designators: &[String], not_fitted: &[String], alternates: &[(String, String)]) -> Vec<VState> {
    designators
        .iter()
        .map(|d| {
            let alt = alternates.iter().find(|(x, _)| x == d).map(|(_, a)| a.as_str());
            state_of(!not_fitted.contains(d), alt)
        })
        .collect()
}

/// The variant section rows for the components `designators` (their `symbol` names the Components pane to choose
/// from). With no active variant the row is greyed out with "No variants". Returns false: a variant change is not
/// a change of the sheet (it has its own requests).
pub fn variant_rows(ui: &mut Ui, st: &mut SheetState, designators: &[String], symbol: &str) -> bool {
    let active = st.variant_not_fitted.clone();
    let alternates = st.variant_alternates.clone();
    let Some((name, not_fitted)) = active else {
        ui_kit::prop_row(ui, "State", |ui| {
            ui.add_enabled_ui(false, |ui| ui.label("No variants"));
        });
        return false;
    };
    let states = states_of(designators, &not_fitted, &alternates);
    let opts = vec![
        (VState::Fitted, "Fitted".to_string()),
        (VState::NotFitted, "Not Fitted".to_string()),
        (VState::Alternate, "Alternate Part".to_string()),
    ];
    let mut picked = None;
    ui_kit::prop_row(ui, "State", |ui| {
        picked = MixedChoice::new("part_var_state", common(&states), &opts).show(ui);
    });
    match picked {
        Some(VState::Fitted) => {
            st.variant_fit_req = Some((name.clone(), designators.to_vec(), true));
            st.variant_alt_req = Some((name.clone(), designators.to_vec(), None));
        }
        Some(VState::NotFitted) => {
            st.variant_fit_req = Some((name.clone(), designators.to_vec(), false));
            st.variant_alt_req = Some((name.clone(), designators.to_vec(), None));
        }
        // Alternate Part is a state of its own once a component is named below (or chosen with Choose...).
        Some(VState::Alternate) | None => {}
    }
    // The Alternate Part row: its component name (typed) and Choose... on a row of its own; shown when every
    // component of the selection is an Alternate Part.
    if common(&states) == Some(VState::Alternate) {
        let names: Vec<String> = designators
            .iter()
            .map(|d| alternates.iter().find(|(x, _)| x == d).map_or(String::new(), |(_, a)| a.clone()))
            .collect();
        let cur = common(&names);
        let mut text = cur.clone().unwrap_or_default();
        ui_kit::prop_row(ui, "Alternate Part", |ui| {
            let w = ui.available_width();
            let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text(crate::ui_kit::mixed::MIXED).desired_width(w));
            if r.changed() {
                st.variant_alt_req = Some((name.clone(), designators.to_vec(), Some(text.clone())));
            }
        });
        ui_kit::prop_row(ui, "", |ui| {
            if ui
                .add(egui::Button::new("Choose\u{2026}").min_size(egui::vec2(60.0, 20.0)))
                .on_hover_text("Show the components of this symbol")
                .clicked()
            {
                st.components_req = Some(symbol.to_string());
            }
        });
    } else if states.contains(&VState::Alternate) {
        ui_kit::prop_row(ui, "Alternate Part", |ui| ui.weak("Mixed"));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_is_fitted_unless_the_variant_lists_it_or_names_an_alternate() {
        let des = vec!["R1".to_string(), "R2".to_string(), "R3".to_string()];
        let alts = vec![("R3".to_string(), "RES-ALT".to_string())];
        assert_eq!(
            states_of(&des, &["R2".to_string()], &alts),
            vec![VState::Fitted, VState::NotFitted, VState::Alternate]
        );
        assert_eq!(states_of(&des, &[], &[]), vec![VState::Fitted; 3]);
    }

    #[test]
    fn an_alternate_wins_over_not_fitted() {
        assert_eq!(state_of(false, Some("X")), VState::Alternate);
        assert_eq!(state_of(false, None), VState::NotFitted);
    }
}
