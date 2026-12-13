//! Project Options, tabs: Comparator, ECO Generation, Options,
//! Multi-Channel, Parameters, Device Sheets.
//!
//! Every struct has a `Default` that is the installation default shown in the reference, and serde
//! reads a missing field as that default. Lists that hold overrides (ECO modes, comparator modes,
//! matching criteria) store only what differs or was touched; the getters fall back to the default.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------------------------
// Comparator
// ---------------------------------------------------------------------------------------------

/// How the comparator treats one kind of difference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompareMode {
    #[default]
    FindDifferences,
    /// Text items only: "Find Differences (Case Insensitive)".
    FindDifferencesCaseInsensitive,
    IgnoreDifferences,
}

impl CompareMode {
    pub const ALL: &'static [CompareMode] = &[
        CompareMode::FindDifferences,
        CompareMode::FindDifferencesCaseInsensitive,
        CompareMode::IgnoreDifferences,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CompareMode::FindDifferences => "Find Differences",
            CompareMode::FindDifferencesCaseInsensitive => "Find Differences (Case Insensitive)",
            CompareMode::IgnoreDifferences => "Ignore Differences",
        }
    }
}

/// Rows of the comparator's tree. Rows after the reference's scroll (the net group and the last
/// component rows) are estimated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CompareItem {
    ChangedChannelClassName,
    ChangedClearancesMatrix,
    ChangedComponentClassName,
    ChangedComponentDesignItemId,
    ChangedConfigurableFootprint,
    ChangedNetClassName,
    ChangedPinFunctions,
    ChangedPinProperties,
    ChangedRoomDefinitions,
    ChangedRule,
    ChangedSimulationModel,
    ChangedXNetClassName,
    ChangedXNetName,
    ChangedXSignalClassName,
    ChannelClassesWithExtraMembers,
    ComponentClassesWithExtraMembers,
    DifferentComponentDescriptions,
    DifferentComments,
    DifferentComponentLibraries,
    NetClassesWithExtraMembers,
    NetsWithExtraMembers,
}

impl CompareItem {
    /// Every row, in the tree's order (groups: components, then nets).
    pub const ALL: &'static [CompareItem] = &[
        CompareItem::ChangedChannelClassName,
        CompareItem::ChangedClearancesMatrix,
        CompareItem::ChangedComponentClassName,
        CompareItem::ChangedComponentDesignItemId,
        CompareItem::ChangedConfigurableFootprint,
        CompareItem::ChangedNetClassName,
        CompareItem::ChangedPinFunctions,
        CompareItem::ChangedPinProperties,
        CompareItem::ChangedRoomDefinitions,
        CompareItem::ChangedRule,
        CompareItem::ChangedSimulationModel,
        CompareItem::ChangedXNetClassName,
        CompareItem::ChangedXNetName,
        CompareItem::ChangedXSignalClassName,
        CompareItem::ChannelClassesWithExtraMembers,
        CompareItem::ComponentClassesWithExtraMembers,
        CompareItem::DifferentComponentDescriptions,
        CompareItem::DifferentComments,
        CompareItem::DifferentComponentLibraries,
        CompareItem::NetClassesWithExtraMembers,
        CompareItem::NetsWithExtraMembers,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CompareItem::ChangedChannelClassName => "Changed Channel Class Name",
            CompareItem::ChangedClearancesMatrix => "Changed Clearances Matrix",
            CompareItem::ChangedComponentClassName => "Changed Component Class Name",
            CompareItem::ChangedComponentDesignItemId => "Changed Component Design Item ID",
            CompareItem::ChangedConfigurableFootprint => "Changed Configurable Footprint",
            CompareItem::ChangedNetClassName => "Changed Net Class Name",
            CompareItem::ChangedPinFunctions => "Changed Pin Functions",
            CompareItem::ChangedPinProperties => "Changed Pin Properties",
            CompareItem::ChangedRoomDefinitions => "Changed Room Definitions",
            CompareItem::ChangedRule => "Changed Rule",
            CompareItem::ChangedSimulationModel => "Changed Simulation Model",
            CompareItem::ChangedXNetClassName => "Changed xNet Class Name",
            CompareItem::ChangedXNetName => "Changed xNet Name",
            CompareItem::ChangedXSignalClassName => "Changed xSignal Class Name",
            CompareItem::ChannelClassesWithExtraMembers => "Channel Classes With Extra Members",
            CompareItem::ComponentClassesWithExtraMembers => "Component Classes With Extra Members",
            CompareItem::DifferentComponentDescriptions => "Different Component Descriptions",
            CompareItem::DifferentComments => "Different Comments",
            CompareItem::DifferentComponentLibraries => "Different Component Libraries",
            CompareItem::NetClassesWithExtraMembers => "Net Classes With Extra Members",
            CompareItem::NetsWithExtraMembers => "Nets With Extra Members",
        }
    }

    /// The group the row sits in (the tree's title row).
    pub fn group(self) -> &'static str {
        match self {
            CompareItem::NetClassesWithExtraMembers | CompareItem::NetsWithExtraMembers => "Differences Associated with Nets",
            _ => "Differences Associated with Components",
        }
    }

    /// Text items can also be compared without case.
    pub fn is_text(self) -> bool {
        matches!(
            self,
            CompareItem::DifferentComments | CompareItem::DifferentComponentLibraries | CompareItem::DifferentComponentDescriptions
        )
    }

    /// The modes the row offers.
    pub fn modes(self) -> &'static [CompareMode] {
        if self.is_text() {
            CompareMode::ALL
        } else {
            &[CompareMode::FindDifferences, CompareMode::IgnoreDifferences]
        }
    }

    pub fn default_mode(self) -> CompareMode {
        match self {
            // The reference compares these text items without case by default.
            CompareItem::DifferentComments | CompareItem::DifferentComponentLibraries => CompareMode::FindDifferencesCaseInsensitive,
            _ => CompareMode::FindDifferences,
        }
    }
}

/// The objects the comparator matches between two versions (Object Matching Criteria table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchObject {
    Net,
    NetClass,
    ComponentClass,
    DifferentialPair,
    StructureClass,
}

impl MatchObject {
    pub const ALL: &'static [MatchObject] = &[
        MatchObject::Net,
        MatchObject::NetClass,
        MatchObject::ComponentClass,
        MatchObject::DifferentialPair,
        MatchObject::StructureClass,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MatchObject::Net => "Net",
            MatchObject::NetClass => "Net Class",
            MatchObject::ComponentClass => "Component Class",
            MatchObject::DifferentialPair => "Differential Pair",
            MatchObject::StructureClass => "Structure Class",
        }
    }
}

/// "Use Name Matching": never, or after the members are matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameMatch {
    Never,
    AfterMemberMatching,
}

/// "Show Manual Matching Dialog": never, or for the objects that found no match.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManualMatch {
    Never,
    ForUnmatchedObjects,
}

/// One row of the Object Matching Criteria table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchCriteria {
    pub object: MatchObject,
    /// 0 to 100.
    pub min_match_pct: u8,
    pub min_matched_members: u32,
    pub name_matching: NameMatch,
    pub manual_dialog: ManualMatch,
}

impl MatchCriteria {
    pub fn default_for(object: MatchObject) -> MatchCriteria {
        let (pct, members, name, manual) = match object {
            MatchObject::DifferentialPair => (50, 1, NameMatch::Never, ManualMatch::Never),
            _ => (75, 3, NameMatch::AfterMemberMatching, ManualMatch::ForUnmatchedObjects),
        };
        MatchCriteria {
            object,
            min_match_pct: pct,
            min_matched_members: members,
            name_matching: name,
            manual_dialog: manual,
        }
    }
}

/// The Comparator tab. Modes and criteria are overrides of the defaults above.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComparatorOptions {
    pub modes: Vec<(CompareItem, CompareMode)>,
    pub matching: Vec<MatchCriteria>,
    /// "Ignore Rules Defined in PCB Only" (on by default).
    pub ignore_pcb_only_rules: bool,
}

impl Default for ComparatorOptions {
    fn default() -> Self {
        ComparatorOptions {
            modes: vec![],
            matching: vec![],
            ignore_pcb_only_rules: true,
        }
    }
}

impl ComparatorOptions {
    pub fn mode(&self, item: CompareItem) -> CompareMode {
        self.modes.iter().rev().find(|(i, _)| *i == item).map_or(item.default_mode(), |(_, m)| *m)
    }

    pub fn set_mode(&mut self, item: CompareItem, mode: CompareMode) {
        match self.modes.iter_mut().find(|(i, _)| *i == item) {
            Some(e) => e.1 = mode,
            None => self.modes.push((item, mode)),
        }
    }

    pub fn criteria(&self, object: MatchObject) -> MatchCriteria {
        self.matching
            .iter()
            .rev()
            .find(|m| m.object == object)
            .copied()
            .unwrap_or_else(|| MatchCriteria::default_for(object))
    }

    pub fn set_criteria(&mut self, c: MatchCriteria) {
        match self.matching.iter_mut().find(|m| m.object == c.object) {
            Some(m) => *m = c,
            None => self.matching.push(c),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// ECO Generation
// ---------------------------------------------------------------------------------------------

/// The modification types of the ECO Generation tab. Each one is a row of the tree; PCBCraft's own
/// change list (`netlist::eco::EcoChange`) maps onto the ones it makes (see `netlist::eco::mod_type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EcoModType {
    AddChannelClassMembers,
    AddChannelClasses,
    AddComponentClassMembers,
    AddComponentClasses,
    AddComponents,
    AddModel,
    AddNets,
    AddNoConnects,
    AddRooms,
    AddXNets,
    AnnotateComponent,
    AnnotateHarnessCable,
    AnnotateHarnessConnectionPoint,
    AnnotateHarnessLayoutCovering,
    AnnotateHarnessLayoutLabel,
    AnnotateHarnessNoConnect,
    AnnotateHarnessShield,
    AnnotateHarnessSplice,
    AnnotateHarnessTwist,
    AnnotateHarnessWire,
    AnnotatePhysicalComponent,
    ChangeChannelClassNames,
    ChangeComponentClassNames,
    ChangeComponentComments,
    ChangeComponentDescriptions,
    ChangeComponentDesignItemId,
    ChangeComponentDesignators,
    ChangeComponentFootprints,
    ChangePinNets,
    RemoveComponents,
    RemoveNets,
    RemoveRooms,
}

impl EcoModType {
    pub const ALL: &'static [EcoModType] = &[
        EcoModType::AddChannelClassMembers,
        EcoModType::AddChannelClasses,
        EcoModType::AddComponentClassMembers,
        EcoModType::AddComponentClasses,
        EcoModType::AddComponents,
        EcoModType::AddModel,
        EcoModType::AddNets,
        EcoModType::AddNoConnects,
        EcoModType::AddRooms,
        EcoModType::AddXNets,
        EcoModType::AnnotateComponent,
        EcoModType::AnnotateHarnessCable,
        EcoModType::AnnotateHarnessConnectionPoint,
        EcoModType::AnnotateHarnessLayoutCovering,
        EcoModType::AnnotateHarnessLayoutLabel,
        EcoModType::AnnotateHarnessNoConnect,
        EcoModType::AnnotateHarnessShield,
        EcoModType::AnnotateHarnessSplice,
        EcoModType::AnnotateHarnessTwist,
        EcoModType::AnnotateHarnessWire,
        EcoModType::AnnotatePhysicalComponent,
        EcoModType::ChangeChannelClassNames,
        EcoModType::ChangeComponentClassNames,
        EcoModType::ChangeComponentComments,
        EcoModType::ChangeComponentDescriptions,
        EcoModType::ChangeComponentDesignItemId,
        EcoModType::ChangeComponentDesignators,
        EcoModType::ChangeComponentFootprints,
        EcoModType::ChangePinNets,
        EcoModType::RemoveComponents,
        EcoModType::RemoveNets,
        EcoModType::RemoveRooms,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EcoModType::AddChannelClassMembers => "Add Channel Class Members",
            EcoModType::AddChannelClasses => "Add Channel Classes",
            EcoModType::AddComponentClassMembers => "Add Component Class Members",
            EcoModType::AddComponentClasses => "Add Component Classes",
            EcoModType::AddComponents => "Add Components",
            EcoModType::AddModel => "Add Model",
            EcoModType::AddNets => "Add Nets",
            EcoModType::AddNoConnects => "Add No Connects",
            EcoModType::AddRooms => "Add Rooms",
            EcoModType::AddXNets => "Add xNets",
            EcoModType::AnnotateComponent => "Annotate Component",
            EcoModType::AnnotateHarnessCable => "Annotate Harness Cable",
            EcoModType::AnnotateHarnessConnectionPoint => "Annotate Harness Connection Point",
            EcoModType::AnnotateHarnessLayoutCovering => "Annotate Harness Layout Covering",
            EcoModType::AnnotateHarnessLayoutLabel => "Annotate Harness Layout Label",
            EcoModType::AnnotateHarnessNoConnect => "Annotate Harness No Connect",
            EcoModType::AnnotateHarnessShield => "Annotate Harness Shield",
            EcoModType::AnnotateHarnessSplice => "Annotate Harness Splice",
            EcoModType::AnnotateHarnessTwist => "Annotate Harness Twist",
            EcoModType::AnnotateHarnessWire => "Annotate Harness Wire",
            EcoModType::AnnotatePhysicalComponent => "Annotate Physical Component",
            EcoModType::ChangeChannelClassNames => "Change Channel Class Names",
            EcoModType::ChangeComponentClassNames => "Change Component Class Names",
            EcoModType::ChangeComponentComments => "Change Component Comments",
            EcoModType::ChangeComponentDescriptions => "Change Component Descriptions",
            EcoModType::ChangeComponentDesignItemId => "Change Component Design Item ID",
            EcoModType::ChangeComponentDesignators => "Change Component Designators",
            EcoModType::ChangeComponentFootprints => "Change Component Footprints",
            EcoModType::ChangePinNets => "Change Pin Nets",
            EcoModType::RemoveComponents => "Remove Components",
            EcoModType::RemoveNets => "Remove Nets",
            EcoModType::RemoveRooms => "Remove Rooms",
        }
    }

    /// The type called `label` (case ignored), for the MCP tool.
    pub fn from_label(label: &str) -> Option<EcoModType> {
        EcoModType::ALL.iter().copied().find(|t| t.label().eq_ignore_ascii_case(label.trim()))
    }
}

/// The ECO Generation tab. `ignored` lists the types set to "Ignore Differences"; the rest generate
/// change orders (the default, as before the tab existed).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EcoGenOptions {
    pub ignored: Vec<EcoModType>,
    /// "Push Component Designator Changes to Annotation File (if any)" (on by default).
    pub push_designators_to_annotation: bool,
}

impl Default for EcoGenOptions {
    fn default() -> Self {
        EcoGenOptions {
            ignored: vec![],
            push_designators_to_annotation: true,
        }
    }
}

impl EcoGenOptions {
    /// True when changes of type `t` generate change orders.
    pub fn generates(&self, t: EcoModType) -> bool {
        !self.ignored.contains(&t)
    }

    pub fn set_generates(&mut self, t: EcoModType, on: bool) {
        self.ignored.retain(|x| *x != t);
        if !on {
            self.ignored.push(t);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------------------------

/// Net Identifier Scope: where a net name is unique. The first entry is the reference's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetScope {
    #[default]
    Global,
    // Estimated: the other scope choices
    Automatic,
    Flat,
    Hierarchical,
    StrictHierarchical,
}

impl NetScope {
    pub const ALL: &'static [NetScope] = &[
        NetScope::Global,
        NetScope::Automatic,
        NetScope::Flat,
        NetScope::Hierarchical,
        NetScope::StrictHierarchical,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NetScope::Global => "Global (Netlabels and ports global)",
            NetScope::Automatic => "Automatic (Based on sheet symbols)",
            NetScope::Flat => "Flat (Netlabels and ports global)",
            NetScope::Hierarchical => "Hierarchical (Netlabels local to sheet)",
            NetScope::StrictHierarchical => "Strict Hierarchical (Ports local to sheet)",
        }
    }
}

/// Sheet Style of the cross references.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SheetRefStyle {
    #[default]
    Name,
    Number,
}

impl SheetRefStyle {
    pub const ALL: &'static [SheetRefStyle] = &[SheetRefStyle::Name, SheetRefStyle::Number];
    pub fn label(self) -> &'static str {
        match self {
            SheetRefStyle::Name => "Name",
            SheetRefStyle::Number => "Number",
        }
    }
}

/// Location Style of the cross references.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocationRefStyle {
    #[default]
    Zone,
    Coordinates,
}

impl LocationRefStyle {
    pub const ALL: &'static [LocationRefStyle] = &[LocationRefStyle::Zone, LocationRefStyle::Coordinates];
    pub fn label(self) -> &'static str {
        match self {
            LocationRefStyle::Zone => "Zone",
            LocationRefStyle::Coordinates => "Coordinates",
        }
    }
}

/// Which ports get cross references ("Display Cross References for: Ports").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortRefs {
    #[default]
    SheetEntryAndPorts,
    PortsOnly,
    SheetEntriesOnly,
    NoPorts,
}

impl PortRefs {
    pub const ALL: &'static [PortRefs] = &[PortRefs::SheetEntryAndPorts, PortRefs::PortsOnly, PortRefs::SheetEntriesOnly, PortRefs::NoPorts];
    pub fn label(self) -> &'static str {
        match self {
            PortRefs::SheetEntryAndPorts => "Sheet Entry & Ports",
            PortRefs::PortsOnly => "Ports Only",
            PortRefs::SheetEntriesOnly => "Sheet Entries Only",
            PortRefs::NoPorts => "None",
        }
    }
}

/// One row of the Diff Pairs table: a net ending in `positive` and its partner ending in `negative`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSuffix {
    pub positive: String,
    pub negative: String,
}

/// The "Options" tab. Empty paths mean the default (the project's output folder of today, no
/// template, no ECO log folder).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectOpts {
    pub output_path: String,
    pub eco_log_path: String,
    pub schematic_template: String,
    pub open_outputs_after_compile: bool,
    pub timestamp_folder: bool,
    pub archive_project_document: bool,
    pub separate_output_folders: bool,
    pub allow_ports_name_nets: bool,
    pub allow_sheet_entries_name_nets: bool,
    pub allow_single_pin_nets: bool,
    pub append_sheet_numbers_to_local_nets: bool,
    pub higher_level_names_priority: bool,
    pub power_port_names_priority: bool,
    pub net_scope: NetScope,
    pub pin_swap_net_labels: bool,
    pub pin_swap_schematic_pins: bool,
    pub auto_sheet_numbering: bool,
    pub auto_cross_references: bool,
    pub new_sheet_symbol_indexing: bool,
    pub sheet_ref_style: SheetRefStyle,
    pub location_ref_style: LocationRefStyle,
    pub follow_preferences_xrefs: bool,
    pub port_refs: PortRefs,
    pub offsheet_connector_refs: bool,
    pub sheet_entry_refs: bool,
    pub diff_pairs: Vec<DiffSuffix>,
}

impl Default for ProjectOpts {
    fn default() -> Self {
        let pair = |p: &str, n: &str| DiffSuffix {
            positive: p.into(),
            negative: n.into(),
        };
        ProjectOpts {
            output_path: String::new(),
            eco_log_path: String::new(),
            schematic_template: String::new(),
            open_outputs_after_compile: true,
            timestamp_folder: false,
            archive_project_document: false,
            separate_output_folders: false,
            allow_ports_name_nets: true,
            allow_sheet_entries_name_nets: true,
            allow_single_pin_nets: false,
            append_sheet_numbers_to_local_nets: false,
            higher_level_names_priority: false,
            power_port_names_priority: false,
            net_scope: NetScope::Global,
            pin_swap_net_labels: true,
            pin_swap_schematic_pins: true,
            auto_sheet_numbering: false,
            auto_cross_references: false,
            new_sheet_symbol_indexing: false,
            sheet_ref_style: SheetRefStyle::Name,
            location_ref_style: LocationRefStyle::Zone,
            follow_preferences_xrefs: true,
            port_refs: PortRefs::SheetEntryAndPorts,
            offsheet_connector_refs: true,
            sheet_entry_refs: false,
            // The same pairs `board::length::find_diff_pairs_by_name` recognises.
            // Estimated: the rows below the scroll
            diff_pairs: vec![pair("_P", "_N"), pair("+", "-"), pair("P", "N")],
        }
    }
}

impl ProjectOpts {
    /// The output folder: `output_path` when set, else `fallback` (the folder of today).
    pub fn output_dir(&self, fallback: &Path) -> PathBuf {
        match self.output_path.trim() {
            "" => fallback.to_path_buf(),
            p => PathBuf::from(p),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Multi-Channel
// ---------------------------------------------------------------------------------------------

/// Room Naming Style: how a channel's room is named.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoomNaming {
    /// The channel's own name: "Ch1" (the reference's default).
    #[default]
    FlatNumericWithNames,
    FlatNumeric,
    HierarchicalWithNames,
}

impl RoomNaming {
    pub const ALL: &'static [RoomNaming] = &[RoomNaming::FlatNumericWithNames, RoomNaming::FlatNumeric, RoomNaming::HierarchicalWithNames];

    pub fn label(self) -> &'static str {
        match self {
            RoomNaming::FlatNumericWithNames => "Flat Numeric With Names",
            RoomNaming::FlatNumeric => "Flat Numeric",
            RoomNaming::HierarchicalWithNames => "Hierarchical With Names",
        }
    }

    /// The room name of channel `channel` (the `index`-th room, from 1) of `bank`; the separator joins
    /// the bank and the channel in the hierarchical style.
    pub fn room_name(self, sep: &str, bank: &str, channel: &str, index: usize) -> String {
        match self {
            RoomNaming::FlatNumericWithNames => channel.to_string(),
            RoomNaming::FlatNumeric => format!("Room{index}"),
            RoomNaming::HierarchicalWithNames => format!("{bank}{sep}{channel}"),
        }
    }
}

/// Designator presets of the Component Naming drop-down (the first is the reference's default).
pub const DESIGNATOR_FORMATS: [&str; 3] = ["$Component_$RoomName", "$Component", "$RoomName_$Component"];

/// The designator of `component` in room `room`: `$Component` and `$RoomName` are replaced.
pub fn designator_for(format: &str, component: &str, room: &str) -> String {
    format.replace("$RoomName", room).replace("$Component", component)
}

/// The Multi-Channel tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MultiChannelOptions {
    pub room_naming: RoomNaming,
    pub level_separator: String,
    pub designator_format: String,
}

impl Default for MultiChannelOptions {
    fn default() -> Self {
        MultiChannelOptions {
            room_naming: RoomNaming::FlatNumericWithNames,
            level_separator: "_".into(),
            designator_format: DESIGNATOR_FORMATS[0].into(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------------------------

/// Names the texts reserve for their automatic values (`[Title]`, `[CurrentDate]`, ...): a project or custom
/// parameter cannot take one of them.
pub const SPECIAL_NAMES: [&str; 10] = [
    "DocumentName",
    "Title",
    "SheetNumber",
    "SheetTotal",
    "CurrentDate",
    "CurrentTime",
    "Date",
    "ProjectName",
    "Version",
    "Variant",
];

/// The standard project parameters (Parameters pane, section Project): fixed names that always exist,
/// for every project. A sheet's own parameter of the same name (`Sheet::params`), when it is set, wins
/// for that sheet.
pub const STANDARD_PARAMS: [&str; 9] = [
    "Title",
    "ApprovedBy",
    "CheckedBy",
    "Author",
    "CompanyName",
    "DrawnBy",
    "Engineer",
    "Organization",
    "Revision",
];

/// One project parameter: `=name` in a title block text gives `value`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectParam {
    pub name: String,
    pub value: String,
}

/// The project's parameters: the custom ones (names are letters, digits and underscores, what a `[Name]`
/// text can hold; Project Options > Parameters) and the standard ones (`STANDARD_PARAMS`, always present).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectParameters {
    pub params: Vec<ProjectParam>,
    /// Standard parameter name -> value ("" = empty). Every name of `STANDARD_PARAMS` reads as "" when absent.
    pub standard: BTreeMap<String, String>,
}

impl ProjectParameters {
    /// Checks a parameter name: letters, digits and `_`, not empty, not one of the title block specials.
    pub fn check_name(name: &str) -> Result<(), String> {
        if name.is_empty() {
            return Err("A parameter needs a name".into());
        }
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("'{name}': a parameter name has only letters, digits and _"));
        }
        if SPECIAL_NAMES.contains(&name) {
            return Err(format!("'{name}' is an automatic value and cannot be a project parameter"));
        }
        if STANDARD_PARAMS.contains(&name) {
            return Err(format!("'{name}' is a standard project parameter: set it in the Parameters pane"));
        }
        Ok(())
    }

    /// Sets a standard parameter (one of `STANDARD_PARAMS`).
    pub fn set_standard(&mut self, name: &str, value: &str) -> Result<(), String> {
        if !STANDARD_PARAMS.contains(&name) {
            return Err(format!("'{name}' is not a standard project parameter"));
        }
        self.standard.insert(name.to_string(), value.to_string());
        Ok(())
    }

    /// The value of a standard parameter ("" when it is empty or the name is not standard).
    pub fn standard_value(&self, name: &str) -> &str {
        self.standard.get(name).map_or("", String::as_str)
    }

    /// Adds the parameter, or sets the value of the one with that name.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        Self::check_name(name)?;
        match self.params.iter_mut().find(|p| p.name == name) {
            Some(p) => p.value = value.to_string(),
            None => self.params.push(ProjectParam {
                name: name.into(),
                value: value.into(),
            }),
        }
        Ok(())
    }

    /// Removes the parameter `name`; false when there is none.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.params.len();
        self.params.retain(|p| p.name != name);
        self.params.len() != before
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|p| p.name == name).map(|p| p.value.as_str())
    }

    /// The parameters as name → value, standard ones included (what the texts read).
    pub fn as_map(&self) -> BTreeMap<String, String> {
        let mut m: BTreeMap<String, String> = STANDARD_PARAMS.iter().map(|n| (n.to_string(), self.standard_value(n).to_string())).collect();
        m.extend(self.params.iter().map(|p| (p.name.clone(), p.value.clone())));
        m
    }
}

// ---------------------------------------------------------------------------------------------
// Device Sheets
// ---------------------------------------------------------------------------------------------

/// One folder of device sheets (reusable sheets the project can place).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSheetFolder {
    pub path: String,
    pub include_sub_folders: bool,
}

/// The Device Sheets tab: the folders in their search order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceSheetOptions {
    pub folders: Vec<DeviceSheetFolder>,
}

impl DeviceSheetOptions {
    /// Adds a folder (trimmed); a folder already listed is refused.
    pub fn add(&mut self, path: &str) -> Result<(), String> {
        let path = path.trim();
        if path.is_empty() {
            return Err("A device sheet folder needs a path".into());
        }
        if self.folders.iter().any(|f| f.path.eq_ignore_ascii_case(path)) {
            return Err(format!("'{path}' is already listed"));
        }
        self.folders.push(DeviceSheetFolder {
            path: path.into(),
            include_sub_folders: false,
        });
        Ok(())
    }

    /// Swaps row `i` with the one above (`up`) or below it; false at the ends.
    pub fn move_row(&mut self, i: usize, up: bool) -> bool {
        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
        match j {
            Some(j) if i < self.folders.len() && j < self.folders.len() => {
                self.folders.swap(i, j);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_json_reads_as_the_installation_defaults() {
        assert_eq!(serde_json::from_str::<ComparatorOptions>("{}").unwrap(), ComparatorOptions::default());
        assert_eq!(serde_json::from_str::<EcoGenOptions>("{}").unwrap(), EcoGenOptions::default());
        assert_eq!(serde_json::from_str::<ProjectOpts>("{}").unwrap(), ProjectOpts::default());
        assert_eq!(serde_json::from_str::<MultiChannelOptions>("{}").unwrap(), MultiChannelOptions::default());
        assert_eq!(serde_json::from_str::<ProjectParameters>("{}").unwrap(), ProjectParameters::default());
        assert_eq!(serde_json::from_str::<DeviceSheetOptions>("{}").unwrap(), DeviceSheetOptions::default());
        let eco = EcoGenOptions::default();
        assert!(eco.push_designators_to_annotation && eco.generates(EcoModType::AddComponents));
        assert!(ComparatorOptions::default().ignore_pcb_only_rules);
        assert_eq!(
            ProjectOpts::default().diff_pairs[0],
            DiffSuffix {
                positive: "_P".into(),
                negative: "_N".into()
            }
        );
    }

    #[test]
    fn a_partial_file_keeps_the_defaults_of_the_missing_fields() {
        let o: ProjectOpts = serde_json::from_str(r#"{"timestamp_folder": true}"#).unwrap();
        assert!(o.timestamp_folder);
        assert!(o.open_outputs_after_compile, "a missing field is the default, not false");
    }

    #[test]
    fn eco_types_have_unique_labels_and_all_is_complete() {
        let mut labels: Vec<&str> = EcoModType::ALL.iter().map(|t| t.label()).collect();
        labels.sort();
        labels.dedup();
        assert_eq!(labels.len(), EcoModType::ALL.len());
        assert_eq!(EcoModType::from_label("add components"), Some(EcoModType::AddComponents));
        assert_eq!(EcoModType::from_label("nonsense"), None);
    }

    #[test]
    fn compare_items_and_match_criteria_fall_back_to_the_defaults() {
        let mut c = ComparatorOptions::default();
        assert_eq!(c.mode(CompareItem::DifferentComments), CompareMode::FindDifferencesCaseInsensitive);
        assert_eq!(c.mode(CompareItem::ChangedRule), CompareMode::FindDifferences);
        c.set_mode(CompareItem::ChangedRule, CompareMode::IgnoreDifferences);
        c.set_mode(CompareItem::ChangedRule, CompareMode::FindDifferences);
        assert_eq!(c.modes.len(), 1, "a second set replaces the first");
        assert_eq!(c.criteria(MatchObject::DifferentialPair).min_match_pct, 50);
        assert_eq!(c.criteria(MatchObject::Net).min_matched_members, 3);
        assert_eq!(CompareItem::ALL.len(), 21, "one entry per tree row");
    }

    #[test]
    fn parameter_names_are_checked_and_set_replaces_the_value() {
        let mut p = ProjectParameters::default();
        p.set("tcaas", "trt").unwrap();
        p.set("tcaas", "abc").unwrap();
        assert_eq!(p.params.len(), 1);
        assert_eq!(p.value("tcaas"), Some("abc"));
        assert!(p.set("bad name", "x").is_err());
        assert!(p.set("", "x").is_err());
        assert!(p.set("Title", "x").is_err(), "a special cannot be shadowed");
        assert!(p.remove("tcaas"));
        assert!(!p.remove("tcaas"));
    }

    #[test]
    fn device_folders_move_and_refuse_duplicates() {
        let mut d = DeviceSheetOptions::default();
        d.add("C:/Lib/A").unwrap();
        d.add("C:/Lib/B").unwrap();
        assert!(d.add("c:/lib/a").is_err());
        assert!(d.move_row(1, true));
        assert_eq!(d.folders[0].path, "C:/Lib/B");
        assert!(!d.move_row(0, true));
        assert!(!d.move_row(1, false));
    }

    #[test]
    fn designator_and_room_names_follow_the_format() {
        assert_eq!(designator_for(DESIGNATOR_FORMATS[0], "U1", "Ch1"), "U1_Ch1");
        assert_eq!(designator_for(DESIGNATOR_FORMATS[2], "U1", "Ch1"), "Ch1_U1");
        assert_eq!(RoomNaming::FlatNumericWithNames.room_name("_", "Bank1", "Ch1", 1), "Ch1");
        assert_eq!(RoomNaming::HierarchicalWithNames.room_name("_", "Bank1", "Ch1", 1), "Bank1_Ch1");
    }
}
