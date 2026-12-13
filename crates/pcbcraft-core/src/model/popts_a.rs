//! Project Options, tabs: General and Class Generation. Error Reporting
//! and Connection Matrix live in `Project::erc_matrix` (`netlist::erc::ErcSettings`).
use serde::{Deserialize, Serialize};

/// General tab. The online group of the reference tab (version control, server folder) is left out:
/// PCBCraft works offline.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralOptions {
    /// Free text describing the project.
    pub description: String,
}

/// Which nets a sheet-level structure class collects ("Scope" column of the Class Generation tab).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClassScope {
    #[default]
    None,
    LocalNetsOnly,
    AllNets,
}

impl ClassScope {
    pub const ALL: [ClassScope; 3] = [ClassScope::None, ClassScope::LocalNetsOnly, ClassScope::AllNets];

    pub fn label(self) -> &'static str {
        match self {
            ClassScope::None => "None",
            ClassScope::LocalNetsOnly => "Local Nets Only",
            ClassScope::AllNets => "All Nets",
        }
    }
}

/// One row of the sheet table of the Class Generation tab (the sheet is named by its document name).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetClassOptions {
    pub sheet: String,
    /// Generate a component class with the components of the sheet.
    pub component_class: bool,
    /// Generate a room for that component class.
    pub rooms: bool,
    /// Net class of the sheet.
    pub scope: ClassScope,
    /// Generate a structure class for the sheet.
    pub structure: bool,
}

impl Default for SheetClassOptions {
    fn default() -> Self {
        SheetClassOptions {
            sheet: String::new(),
            component_class: true,
            rooms: false,
            scope: ClassScope::None,
            structure: false,
        }
    }
}

/// Class Generation tab. The options are saved with the project; the classes themselves are not
/// created from them yet (no generator exists for classes from the sheet structure or from buses; the
/// class editing core in `model/classes.rs` works on explicit members).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClassGenOptions {
    pub bus_net_classes: bool,
    pub bus_section_net_classes: bool,
    pub component_net_classes: bool,
    pub harness_net_classes: bool,
    /// Per sheet; a sheet with no row here uses `SheetClassOptions::default()`.
    pub sheets: Vec<SheetClassOptions>,
    pub user_component_classes: bool,
    /// Only used while `user_component_classes` is on.
    pub user_rooms: bool,
    pub user_net_classes: bool,
}

impl Default for ClassGenOptions {
    fn default() -> Self {
        ClassGenOptions {
            bus_net_classes: true,
            bus_section_net_classes: false,
            component_net_classes: false,
            harness_net_classes: false,
            sheets: vec![],
            user_component_classes: false,
            user_rooms: false,
            user_net_classes: true,
        }
    }
}

impl ClassGenOptions {
    /// The row of a sheet (the default row when none is stored).
    pub fn sheet(&self, name: &str) -> SheetClassOptions {
        self.sheets.iter().find(|s| s.sheet == name).cloned().unwrap_or_else(|| SheetClassOptions {
            sheet: name.to_string(),
            ..Default::default()
        })
    }

    /// The row of a sheet for editing; it is added when missing.
    pub fn sheet_mut(&mut self, name: &str) -> &mut SheetClassOptions {
        if let Some(i) = self.sheets.iter().position(|s| s.sheet == name) {
            return &mut self.sheets[i];
        }
        self.sheets.push(SheetClassOptions {
            sheet: name.to_string(),
            ..Default::default()
        });
        self.sheets.last_mut().unwrap()
    }

    /// The grey summary under the sheet table: what the automatic options will produce for `sheets`
    /// (document names).
    pub fn summary(&self, sheets: &[String]) -> String {
        let rows: Vec<SheetClassOptions> = sheets.iter().map(|s| self.sheet(s)).collect();
        let comp = rows.iter().filter(|r| r.component_class).count();
        let rooms = rows.iter().filter(|r| r.component_class && r.rooms).count();
        let nets = rows.iter().filter(|r| r.scope != ClassScope::None).count();
        let structure = rows.iter().filter(|r| r.structure).count();
        let mut out = String::new();
        let mut kinds: Vec<&str> = vec![];
        if self.bus_net_classes {
            kinds.push("each bus");
        }
        if self.bus_section_net_classes {
            kinds.push("each bus section");
        }
        if self.component_net_classes {
            kinds.push("each component");
        }
        if self.harness_net_classes {
            kinds.push("each named signal harness");
        }
        if kinds.is_empty() {
            out.push_str("No net classes will be generated for buses, components or harnesses. ");
        } else {
            out.push_str(&format!("A net class will be generated for {}. ", kinds.join(", ")));
        }
        out.push_str(&format!(
            "{comp} component class{} ({}), {nets} net class{} and {structure} structure class{} at sheet level.",
            if comp == 1 { "" } else { "es" },
            if rooms == 0 {
                "none with rooms".to_string()
            } else {
                format!("{rooms} with rooms")
            },
            if nets == 1 { "" } else { "es" },
            if structure == 1 { "" } else { "es" },
        ));
        out
    }

    /// The summary of the user-defined classes block.
    pub fn user_summary(&self) -> String {
        let mut v = vec![];
        if self.user_component_classes {
            v.push(if self.user_rooms {
                "component classes with a room each"
            } else {
                "component classes"
            });
        }
        if self.user_net_classes {
            v.push("net classes");
        }
        if v.is_empty() {
            "No user-defined classes will be generated.".into()
        } else {
            format!(
                "User-defined {} will be generated from the parameter sets attached to components, nets, buses and wires: the parameter named ClassName gives the class.",
                v.join(" and ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_reference_tab() {
        let c = ClassGenOptions::default();
        assert!(c.bus_net_classes && !c.bus_section_net_classes && !c.component_net_classes && !c.harness_net_classes);
        assert!(!c.user_component_classes && !c.user_rooms && c.user_net_classes);
        let s = c.sheet("A.SchDoc");
        assert!(s.component_class && !s.rooms && !s.structure);
        assert_eq!(s.scope, ClassScope::None);
        assert_eq!(GeneralOptions::default().description, "");
    }

    #[test]
    fn old_files_without_the_fields_read_back_as_default() {
        let c: ClassGenOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(c, ClassGenOptions::default());
        let g: GeneralOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(g, GeneralOptions::default());
    }

    #[test]
    fn sheet_rows_are_added_on_edit_and_summarised() {
        let mut c = ClassGenOptions::default();
        let sheets = vec!["A.SchDoc".to_string(), "B.SchDoc".to_string()];
        assert!(c
            .summary(&sheets)
            .contains("2 component classes (none with rooms), 0 net classes and 0 structure classes"));
        c.sheet_mut("B.SchDoc").rooms = true;
        c.sheet_mut("B.SchDoc").scope = ClassScope::LocalNetsOnly;
        assert_eq!(c.sheets.len(), 1);
        let t = c.summary(&sheets);
        assert!(t.contains("1 with rooms") && t.contains("1 net class "), "{t}");
        let back: ClassGenOptions = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
