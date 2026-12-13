//! The part-type drop-down of a library component: a reusable widget the component editor puts
//! next to its Type field. The drop-down only reports the template picked; the editor decides whether to apply
//! it at once or ask first (`part_types::switch_part_type`). The list ends with "(untyped)", which only clears
//! the type and keeps every parameter.

use crate::library::LibComponent;
use crate::part_types::{self, PartType};
use eframe::egui;

/// The label of the drop-down when the component has no type.
pub const UNTYPED: &str = "(untyped)";

/// A drop-down of `types` for component `c`. Returns the name of the template picked, "" for untyped, when the
/// pick differs from the component's type (None otherwise). Under the box a weak line names the required
/// parameters the component's type still lacks.
pub fn part_type_combo(ui: &mut egui::Ui, c: &LibComponent, types: &[PartType]) -> Option<String> {
    let mut picked = None;
    let shown = if c.component_type.is_empty() {
        UNTYPED.to_string()
    } else {
        c.component_type.clone()
    };
    crate::ui_kit::combo(ui, ("part_type_combo", c.name.as_str()), shown, crate::ui_kit::ComboW::Medium, |ui| {
        if ui.selectable_label(c.component_type.is_empty(), UNTYPED).clicked() {
            picked = Some(String::new());
        }
        for t in types {
            if ui.selectable_label(c.component_type == t.name, &t.name).clicked() {
                picked = Some(t.name.clone());
            }
        }
    });
    if let Some(t) = types.iter().find(|t| t.name == c.component_type) {
        let missing = part_types::missing_required(c, t);
        if !missing.is_empty() {
            ui.weak(format!("missing: {}", missing.join(", ")));
        }
    }
    picked.filter(|p| !p.eq_ignore_ascii_case(&c.component_type) && !(p.is_empty() && c.component_type.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untyped_label_is_fixed() {
        assert_eq!(UNTYPED, "(untyped)");
    }
}
