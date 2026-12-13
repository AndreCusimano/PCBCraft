//! Assembly variants: per variant, which components are fitted and which parameters differ.

use serde::{Deserialize, Serialize};

use super::{PartType, Project, Sheet};
use std::collections::BTreeMap;

/// The entry of `Project::variants` that means "no variation" (always at index 0).
pub const NO_VARIATION: &str = "[No Variations]";

/// Stands in for a variant that is named in `Project::variants` but has no definition yet.
static EMPTY_VARIANT: Variant = Variant {
    name: String::new(),
    items: Vec::new(),
    alternates: Vec::new(),
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VariantItem {
    /// Component designator (as on the schematic).
    pub designator: String,
    /// false = Not Fitted (DNP).
    pub fitted: bool,
    /// Parameter overrides, e.g. ("Value", "4k7") or ("Comment", ...).
    #[serde(default)]
    pub params: Vec<(String, String)>,
    /// The Type of the component in this variant (Standard, Do Not Place, Not in BOM), when it differs
    /// from the base Type (`Part.bom_type`). None = the base Type (format 10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PartType>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Variant {
    pub name: String,
    #[serde(default)]
    pub items: Vec<VariantItem>,
    /// Alternate Part per designator: (designator, name of the component it is swapped for). Not used by the BOM
    /// or ECO yet (format 38 Properties > Variant).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternates: Vec<(String, String)>,
}

impl Variant {
    /// Whether `designator` is fitted in this variant (not listed = fitted).
    pub fn is_fitted(&self, designator: &str) -> bool {
        self.items.iter().find(|i| i.designator == designator).is_none_or(|i| i.fitted)
    }

    /// The value of `param` for `designator` in this variant, if overridden.
    pub fn param(&self, designator: &str, param: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|i| i.designator == designator)?
            .params
            .iter()
            .find(|(k, _)| k == param)
            .map(|(_, v)| v.as_str())
    }

    /// The effective Type of `designator` in this variant, given its base Type. No item = base; an
    /// override wins; an old item that is not fitted (no `kind`) is Do Not Place.
    pub fn part_type(&self, designator: &str, base: PartType) -> PartType {
        match self.items.iter().find(|i| i.designator == designator) {
            None => base,
            Some(i) => i.kind.unwrap_or(if i.fitted { base } else { PartType::DoNotPlace }),
        }
    }

    /// The effective Type of every part of `sheet` in this variant, by designator (see `Sheet::bom_type_of`).
    pub fn sheet_types(&self, sheet: &Sheet) -> BTreeMap<String, PartType> {
        sheet
            .parts
            .iter()
            .map(|p| (p.designator.clone(), self.part_type(&p.designator, p.bom_type)))
            .collect()
    }

    /// Sets the Type override of `designator` (None = the base Type again). The item is fitted, so
    /// an old not-fitted flag does not win over the new Type.
    pub fn set_kind(&mut self, designator: &str, kind: Option<PartType>) {
        let item = self.item_mut(designator);
        item.kind = kind;
        item.fitted = true;
        self.tidy();
    }

    /// Sets whether `designator` is fitted. An item that is fitted with no overrides is not stored.
    pub fn set_fitted(&mut self, designator: &str, fitted: bool) {
        self.item_mut(designator).fitted = fitted;
        self.tidy();
    }

    /// The Alternate Part of `designator` in this variant, if it has one.
    pub fn alternate(&self, designator: &str) -> Option<&str> {
        self.alternates.iter().find(|(d, _)| d == designator).map(|(_, a)| a.as_str())
    }

    /// Sets (or, with None or an empty name, clears) the Alternate Part of `designator`.
    pub fn set_alternate(&mut self, designator: &str, alt: Option<String>) {
        self.alternates.retain(|(d, _)| d != designator);
        if let Some(a) = alt.map(|a| a.trim().to_string()).filter(|a| !a.is_empty()) {
            self.alternates.push((designator.to_string(), a));
        }
    }

    /// Sets (or, with an empty `value`, clears) one parameter override of `designator`.
    pub fn set_param(&mut self, designator: &str, param: &str, value: &str) {
        let item = self.item_mut(designator);
        item.params.retain(|(k, _)| k != param);
        if !value.is_empty() {
            item.params.push((param.to_string(), value.to_string()));
        }
        self.tidy();
    }

    fn item_mut(&mut self, designator: &str) -> &mut VariantItem {
        let i = match self.items.iter().position(|i| i.designator == designator) {
            Some(i) => i,
            None => {
                self.items.push(VariantItem {
                    designator: designator.to_string(),
                    fitted: true,
                    params: vec![],
                    kind: None,
                });
                self.items.len() - 1
            }
        };
        &mut self.items[i]
    }

    /// Drops the items that say nothing (fitted, no overrides, base Type): an unlisted designator means the same.
    fn tidy(&mut self) {
        self.items.retain(|i| !(i.fitted && i.params.is_empty() && i.kind.is_none()));
    }
}

impl Project {
    /// The definition of a variant named in `variants`. A known name without a definition gives an
    /// empty variant (everything fitted, no overrides). None for a name that is not a variant.
    pub fn variant(&self, name: &str) -> Option<&Variant> {
        if !self.variants.iter().any(|v| v == name) {
            return None;
        }
        Some(self.variant_defs.iter().find(|d| d.name == name).unwrap_or(&EMPTY_VARIANT))
    }

    /// The definition of the current variant; None when the current one is "[No Variations]".
    pub fn current_variant_def(&self) -> Option<&Variant> {
        if self.current_variant == 0 {
            return None;
        }
        self.variants.get(self.current_variant).and_then(|n| self.variant(n))
    }

    /// The effective Type of `designator` (base Type `base`) in the current variant. "[No Variations]"
    /// gives the base Type.
    pub fn part_type(&self, designator: &str, base: PartType) -> PartType {
        self.current_variant_def().map_or(base, |v| v.part_type(designator, base))
    }

    /// The effective Type of every part of `sheet` in the current variant, by designator. Empty when
    /// the current variant is "[No Variations]" (the base Types apply): see `Sheet::bom_type_of`.
    pub fn active_part_types(&self, sheet: &Sheet) -> BTreeMap<String, PartType> {
        self.current_variant_def().map_or_else(BTreeMap::new, |v| v.sheet_types(sheet))
    }

    /// A copy of `sheet` drawn in the current variant (for the plots); the sheet itself when the
    /// current variant is "[No Variations]".
    pub fn sheet_in_variant<'a>(&self, sheet: &'a Sheet) -> std::borrow::Cow<'a, Sheet> {
        let types = self.active_part_types(sheet);
        if types.is_empty() {
            return std::borrow::Cow::Borrowed(sheet);
        }
        let mut s = sheet.clone();
        s.variant_types = types;
        std::borrow::Cow::Owned(s)
    }

    /// Designators of every schematic part whose effective Type in variant `v` (None = base Types) is `ty`.
    pub fn designators_of_type(&self, v: Option<&Variant>, ty: impl Fn(PartType) -> bool) -> Vec<String> {
        let mut out = vec![];
        for doc in &self.docs {
            if let crate::model::DocKind::Sheet(s) = &doc.kind {
                for p in &s.parts {
                    let t = v.map_or(p.bom_type, |v| v.part_type(&p.designator, p.bom_type));
                    if ty(t) {
                        out.push(p.designator.clone());
                    }
                }
            }
        }
        out
    }

    /// Designators whose 3D bodies are not drawn in the current variant: Do Not Place or Not in BOM.
    pub fn unmounted_3d_designators(&self) -> Vec<String> {
        self.unmounted_3d_for(self.current_variant_def())
    }

    /// As `unmounted_3d_designators`, for variant `v` (None = the base Types).
    pub fn unmounted_3d_for(&self, v: Option<&Variant>) -> Vec<String> {
        self.designators_of_type(v, |t| t.crossed())
    }

    /// Replaces the items of variant `variant` (its definition is created when missing). The items are
    /// tidied as the other edits do.
    pub fn set_variant_items(&mut self, variant: &str, items: Vec<VariantItem>) -> Result<(), String> {
        let d = self.variant_def_mut(variant)?;
        d.items = items;
        d.tidy();
        Ok(())
    }

    /// Designators of the schematic parts of the project (power symbols included), in document order.
    pub fn designators(&self) -> Vec<String> {
        self.docs
            .iter()
            .filter_map(|d| if let crate::model::DocKind::Sheet(s) = &d.kind { Some(s) } else { None })
            .flat_map(|s| s.parts.iter().map(|p| p.designator.clone()))
            .filter(|d| !d.is_empty())
            .collect()
    }

    /// Sets the Type override of `designator` in variant `variant` (None = the base Type again).
    pub fn set_variant_kind(&mut self, variant: &str, designator: &str, kind: Option<PartType>) -> Result<(), String> {
        self.variant_def_mut(variant)?.set_kind(designator, kind);
        Ok(())
    }

    /// Adds a variant (fitted everything, no overrides). Names must be non-empty and unique.
    pub fn add_variant(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("The variant needs a name".into());
        }
        if self.variants.iter().any(|v| v.eq_ignore_ascii_case(name)) {
            return Err(format!("A variant called '{name}' already exists"));
        }
        self.variants.push(name.to_string());
        self.variant_defs.push(Variant {
            name: name.to_string(),
            items: vec![],
            alternates: vec![],
        });
        Ok(())
    }

    /// Removes a variant and its definition. The "[No Variations]" entry cannot be removed; when the
    /// current variant goes, the current one becomes "[No Variations]".
    pub fn remove_variant(&mut self, name: &str) -> Result<(), String> {
        let i = self
            .variants
            .iter()
            .position(|v| v == name)
            .ok_or_else(|| format!("No variant called '{name}'"))?;
        if i == 0 {
            return Err("The [No Variations] entry cannot be removed".into());
        }
        let current = self.current_variant;
        self.variants.remove(i);
        self.variant_defs.retain(|d| d.name != name);
        self.current_variant = if current == i {
            0
        } else if current > i {
            current - 1
        } else {
            current
        };
        Ok(())
    }

    /// Sets whether `designator` is fitted in variant `variant`.
    /// Sets the Alternate Part of `designator` in the named variant (None clears it).
    pub fn set_variant_alternate(&mut self, variant: &str, designator: &str, alt: Option<String>) -> Result<(), String> {
        self.variant_def_mut(variant)?.set_alternate(designator, alt);
        Ok(())
    }

    pub fn set_fitted(&mut self, variant: &str, designator: &str, fitted: bool) -> Result<(), String> {
        self.variant_def_mut(variant)?.set_fitted(designator, fitted);
        Ok(())
    }

    /// Sets (or with an empty `value`, clears) a parameter override of `designator` in `variant`.
    pub fn set_variant_param(&mut self, variant: &str, designator: &str, param: &str, value: &str) -> Result<(), String> {
        self.variant_def_mut(variant)?.set_param(designator, param, value);
        Ok(())
    }

    /// The definition of a variant to edit; creates it when the name is a variant without one.
    fn variant_def_mut(&mut self, name: &str) -> Result<&mut Variant, String> {
        let i = self
            .variants
            .iter()
            .position(|v| v == name)
            .ok_or_else(|| format!("No variant called '{name}'"))?;
        if i == 0 {
            return Err("The [No Variations] entry has no contents to change".into());
        }
        match self.variant_defs.iter().position(|d| d.name == name) {
            Some(d) => Ok(&mut self.variant_defs[d]),
            None => {
                self.variant_defs.push(Variant {
                    name: name.to_string(),
                    items: vec![],
                    alternates: vec![],
                });
                Ok(self.variant_defs.last_mut().expect("just pushed"))
            }
        }
    }
}

impl Project {
    /// Renames a variant (not the [No Variations] entry), keeping its definition. Names stay unique,
    /// ignoring case.
    pub fn rename_variant(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("The variant needs a name".into());
        }
        let i = self
            .variants
            .iter()
            .position(|v| v == old)
            .ok_or_else(|| format!("No variant called '{old}'"))?;
        if i == 0 {
            return Err("The [No Variations] entry cannot be renamed".into());
        }
        if self.variants.iter().enumerate().any(|(j, v)| j != i && v.eq_ignore_ascii_case(new)) {
            return Err(format!("A variant called '{new}' already exists"));
        }
        self.variants[i] = new.to_string();
        for d in self.variant_defs.iter_mut().filter(|d| d.name == old) {
            d.name = new.to_string();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let mut p = Project::new("Test.PrjPcb".into());
        p.add_variant("Prod").unwrap();
        p.add_variant("Dev").unwrap();
        p
    }

    #[test]
    fn add_variant_keeps_names_and_defs_in_step() {
        let p = project();
        assert_eq!(p.variants, vec![NO_VARIATION, "Prod", "Dev"]);
        assert_eq!(p.variant_defs.len(), 2);
        assert_eq!(p.variant("Prod").unwrap().name, "Prod");
        assert!(p.variant("Nope").is_none());
    }

    #[test]
    fn add_variant_rejects_empty_and_duplicate_names() {
        let mut p = project();
        assert!(p.add_variant("  ").is_err());
        assert!(p.add_variant("prod").is_err());
        assert!(p.add_variant(NO_VARIATION).is_err());
        assert_eq!(p.variants.len(), 3);
    }

    #[test]
    fn known_variant_without_def_is_empty() {
        let mut p = Project::new("T.PrjPcb".into());
        p.variants.push("Prod".into());
        let v = p.variant("Prod").unwrap();
        assert!(v.items.is_empty());
        assert!(v.is_fitted("R1"));
        assert_eq!(v.param("R1", "Value"), None);
    }

    #[test]
    fn current_variant_def_follows_the_index() {
        let mut p = project();
        assert!(p.current_variant_def().is_none());
        p.current_variant = 1;
        assert_eq!(p.current_variant_def().unwrap().name, "Prod");
    }

    #[test]
    fn set_fitted_and_param_go_to_the_named_variant_only() {
        let mut p = project();
        p.set_fitted("Prod", "R2", false).unwrap();
        p.set_variant_param("Dev", "R1", "Value", "4k7").unwrap();
        assert!(!p.variant("Prod").unwrap().is_fitted("R2"));
        assert!(p.variant("Dev").unwrap().is_fitted("R2"));
        assert_eq!(p.variant("Dev").unwrap().param("R1", "Value"), Some("4k7"));
        assert_eq!(p.variant("Prod").unwrap().param("R1", "Value"), None);
    }

    #[test]
    fn variant_edits_reject_unknown_and_no_variation() {
        let mut p = project();
        assert!(p.set_fitted("Nope", "R1", false).is_err());
        assert!(p.set_fitted(NO_VARIATION, "R1", false).is_err());
        assert!(p.set_variant_param(NO_VARIATION, "R1", "Value", "1k").is_err());
    }

    #[test]
    fn default_items_are_not_stored() {
        let mut p = project();
        p.set_fitted("Prod", "R2", false).unwrap();
        p.set_fitted("Prod", "R2", true).unwrap();
        p.set_variant_param("Prod", "R1", "Value", "1k").unwrap();
        p.set_variant_param("Prod", "R1", "Value", "").unwrap();
        assert!(p.variant("Prod").unwrap().items.is_empty());
    }

    #[test]
    fn effective_type_follows_override_then_old_flag_then_base() {
        let mut p = project();
        // Base Standard; no item: base.
        assert_eq!(p.variant("Prod").unwrap().part_type("R1", PartType::Standard), PartType::Standard);
        // Override wins over the base.
        p.set_variant_kind("Prod", "R1", Some(PartType::DoNotPlace)).unwrap();
        assert_eq!(p.variant("Prod").unwrap().part_type("R1", PartType::Standard), PartType::DoNotPlace);
        // Old files: fitted = false and no kind is Do Not Place, whatever the base.
        p.set_fitted("Prod", "R2", false).unwrap();
        assert_eq!(p.variant("Prod").unwrap().part_type("R2", PartType::NotInBom), PartType::DoNotPlace);
        // Fitted again with an override of Standard: a base DNP part is mounted.
        p.set_variant_kind("Prod", "R3", Some(PartType::Standard)).unwrap();
        assert_eq!(p.variant("Prod").unwrap().part_type("R3", PartType::DoNotPlace), PartType::Standard);
        // Back to the base Type drops the item.
        p.set_variant_kind("Prod", "R1", None).unwrap();
        assert!(p.variant("Prod").unwrap().items.iter().all(|i| i.designator != "R1"));
        // The variant "Dev" is untouched.
        assert_eq!(p.variant("Dev").unwrap().part_type("R1", PartType::Standard), PartType::Standard);
    }

    #[test]
    fn format_9_items_read_with_the_old_meaning() {
        // A version 9 file: an item with fitted = false and no kind is Do Not Place.
        let old: VariantItem = serde_json::from_str(r#"{"designator":"R1","fitted":false}"#).unwrap();
        assert_eq!(old.kind, None);
        assert_eq!(
            Variant {
                name: "V".into(),
                items: vec![old],
                ..Default::default()
            }
            .part_type("R1", PartType::Standard),
            PartType::DoNotPlace
        );
        // Without an override nothing is written for the base Type.
        let mut v = Variant {
            name: "V".into(),
            items: vec![],
            ..Default::default()
        };
        v.set_kind("R1", None);
        assert!(!serde_json::to_string(&v).unwrap().contains("kind"));
    }

    #[test]
    fn project_part_type_uses_the_current_variant_only() {
        let mut p = project();
        p.set_variant_kind("Dev", "C2", Some(PartType::NotInBom)).unwrap();
        assert_eq!(p.part_type("C2", PartType::Standard), PartType::Standard, "[No Variations] is the base");
        p.current_variant = 2;
        assert_eq!(p.part_type("C2", PartType::Standard), PartType::NotInBom);
        assert!(p.set_variant_kind(NO_VARIATION, "C2", Some(PartType::DoNotPlace)).is_err());
    }

    #[test]
    fn remove_variant_fixes_the_current_index() {
        let mut p = project();
        p.current_variant = 2; // Dev
        p.remove_variant("Prod").unwrap();
        assert_eq!(p.variants, vec![NO_VARIATION, "Dev"]);
        assert_eq!(p.current_variant, 1);
        assert_eq!(p.variant_defs.len(), 1);
        p.remove_variant("Dev").unwrap();
        assert_eq!(p.current_variant, 0);
        assert!(p.remove_variant(NO_VARIATION).is_err());
        assert!(p.remove_variant("Dev").is_err());
    }
}
