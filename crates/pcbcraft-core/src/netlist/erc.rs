//! Electrical rules check on a netlist.

use super::{Netlist, NlNet, PinRef, SchLocation};
use crate::model::{DocKind, PinType, PortIo, Project};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ErcLevel {
    NoReport,
    Warning,
    Error,
    Fatal,
}

/// The 17 electrical types of the Connection Matrix, in the order of its rows and columns:
/// eight pin types, the ports of a sheet, the entries of a sheet symbol, and "Unconnected".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConnType {
    InputPin,
    IoPin,
    OutputPin,
    OpenCollectorPin,
    PassivePin,
    HiZPin,
    OpenEmitterPin,
    PowerPin,
    InputPort,
    OutputPort,
    BidirectionalPort,
    UnspecifiedPort,
    InputSheetEntry,
    OutputSheetEntry,
    BidirectionalSheetEntry,
    UnspecifiedSheetEntry,
    Unconnected,
}

pub const N_CONN: usize = 17;

pub const CONN_TYPES: [ConnType; N_CONN] = [
    ConnType::InputPin,
    ConnType::IoPin,
    ConnType::OutputPin,
    ConnType::OpenCollectorPin,
    ConnType::PassivePin,
    ConnType::HiZPin,
    ConnType::OpenEmitterPin,
    ConnType::PowerPin,
    ConnType::InputPort,
    ConnType::OutputPort,
    ConnType::BidirectionalPort,
    ConnType::UnspecifiedPort,
    ConnType::InputSheetEntry,
    ConnType::OutputSheetEntry,
    ConnType::BidirectionalSheetEntry,
    ConnType::UnspecifiedSheetEntry,
    ConnType::Unconnected,
];

impl ConnType {
    pub fn index(self) -> usize {
        self as usize
    }

    /// The label of the matrix row / column.
    pub fn name(self) -> &'static str {
        match self {
            ConnType::InputPin => "Input Pin",
            ConnType::IoPin => "IO Pin",
            ConnType::OutputPin => "Output Pin",
            ConnType::OpenCollectorPin => "Open Collector Pin",
            ConnType::PassivePin => "Passive Pin",
            ConnType::HiZPin => "HiZ Pin",
            ConnType::OpenEmitterPin => "Open Emitter Pin",
            ConnType::PowerPin => "Power Pin",
            ConnType::InputPort => "Input Port",
            ConnType::OutputPort => "Output Port",
            ConnType::BidirectionalPort => "Bidirectional Port",
            ConnType::UnspecifiedPort => "Unspecified Port",
            ConnType::InputSheetEntry => "Input Sheet Entry",
            ConnType::OutputSheetEntry => "Output Sheet Entry",
            ConnType::BidirectionalSheetEntry => "Bidirectional Sheet Entry",
            ConnType::UnspecifiedSheetEntry => "Unspecified Sheet Entry",
            ConnType::Unconnected => "Unconnected",
        }
    }

    pub fn from_pin(t: PinType) -> ConnType {
        match t {
            PinType::Input => ConnType::InputPin,
            PinType::Output => ConnType::OutputPin,
            PinType::Bidirectional => ConnType::IoPin,
            PinType::Passive => ConnType::PassivePin,
            PinType::Power => ConnType::PowerPin,
            PinType::OpenCollector => ConnType::OpenCollectorPin,
            PinType::OpenEmitter => ConnType::OpenEmitterPin,
            PinType::HiZ => ConnType::HiZPin,
        }
    }

    pub fn from_port(io: PortIo) -> ConnType {
        match io {
            PortIo::Input => ConnType::InputPort,
            PortIo::Output => ConnType::OutputPort,
            PortIo::Bidirectional => ConnType::BidirectionalPort,
            PortIo::Unspecified => ConnType::UnspecifiedPort,
        }
    }

    pub fn from_entry(io: PortIo) -> ConnType {
        match io {
            PortIo::Input => ConnType::InputSheetEntry,
            PortIo::Output => ConnType::OutputSheetEntry,
            PortIo::Bidirectional => ConnType::BidirectionalSheetEntry,
            PortIo::Unspecified => ConnType::UnspecifiedSheetEntry,
        }
    }

    /// The pin type of a pin row, `None` for ports, entries and "Unconnected".
    pub fn pin_type(self) -> Option<PinType> {
        ALL_TYPES.iter().copied().find(|&t| ConnType::from_pin(t) == self)
    }
}

/// Connection type from its name (`Input Pin`, `output port`, `UnspecifiedSheetEntry`, `Unconnected`;
/// a bare pin-type name such as `Output` or `OpenCollector` means the pin).
pub fn parse_conn_type(s: &str) -> Option<ConnType> {
    let key: String = s.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).collect::<String>().to_ascii_lowercase();
    CONN_TYPES
        .iter()
        .copied()
        .find(|t| t.name().replace(' ', "").to_ascii_lowercase() == key)
        .or_else(|| parse_pin_type(s).map(ConnType::from_pin))
}

/// Next level when a matrix cell is clicked: No Report, Warning, Error, Fatal Error, and round.
pub fn cycle_level(l: ErcLevel) -> ErcLevel {
    match l {
        ErcLevel::NoReport => ErcLevel::Warning,
        ErcLevel::Warning => ErcLevel::Error,
        ErcLevel::Error => ErcLevel::Fatal,
        ErcLevel::Fatal => ErcLevel::NoReport,
    }
}

/// One entry of the Error Reporting list: a check with its group, label and standard level.
/// `run` = the ERC performs it; the others are only stored (their level is kept in the project).
#[derive(Clone, Copy, Debug)]
pub struct ErrCheck {
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub default: ErcLevel,
    pub run: bool,
}

const fn chk(group: &'static str, id: &'static str, label: &'static str, default: ErcLevel, run: bool) -> ErrCheck {
    ErrCheck {
        id,
        group,
        label,
        default,
        run,
    }
}

const NR: ErcLevel = ErcLevel::NoReport;
const WA: ErcLevel = ErcLevel::Warning;
const ER: ErcLevel = ErcLevel::Error;
const FA: ErcLevel = ErcLevel::Fatal;

/// The Error Reporting list, group by group, each group sorted by label. The rows seen in the
/// the first ones (documents, harnesses, the first twelve of nets) are exact, the rest is
/// estimated. The ids of the seven first performed checks are
/// the names of the `ErcSettings` fields; the other levels live in `ErcSettings::other`.
pub const ERROR_CHECKS: &[ErrCheck] = &[
    chk(
        "Violations Associated with Buses",
        "bus_index_out_of_range",
        "Bus Indices out of range",
        ER,
        false,
    ),
    chk("Violations Associated with Buses", "bus_range_syntax", "Bus Range Syntax Errors", ER, false),
    chk(
        "Violations Associated with Buses",
        "illegal_bus_definition",
        "Illegal Bus Definitions",
        ER,
        false,
    ),
    chk("Violations Associated with Buses", "illegal_bus_range", "Illegal Bus Range Values", ER, false),
    chk(
        "Violations Associated with Buses",
        "bus_label_order",
        "Mismatched Bus Label Ordering",
        WA,
        false,
    ),
    chk("Violations Associated with Buses", "bus_width_mismatch", "Mismatched Bus Widths", ER, false),
    chk(
        "Violations Associated with Buses",
        "bus_section_order",
        "Mismatched Bus-Section Index Ordering",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Buses",
        "bus_wire_mismatch",
        "Mismatched Bus/Wire Object on Wire/Bus",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Buses",
        "bus_electrical_mismatch",
        "Mismatched Electrical Types on Bus",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Buses",
        "bus_generic_first",
        "Mismatched Generics on Bus (First Index)",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Buses",
        "bus_generic_second",
        "Mismatched Generics on Bus (Second Index)",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Buses",
        "bus_mixed_labeling",
        "Mixed Generic and Numeric Bus Labeling",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "impl_duplicate_pins",
        "Component Implementations with Duplicate Pins Usage",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "impl_missing_pins",
        "Component Implementations with Missing Pins in Sequence",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "duplicate_subparts",
        "Components containing duplicate sub-parts",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "duplicate_implementations",
        "Components with Duplicate Implementations",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "duplicate_component_pins",
        "Components with Duplicate Pins",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "duplicate_designator",
        "Duplicate Component Designators",
        ER,
        true,
    ),
    chk(
        "Violations Associated with Components",
        "duplicate_models",
        "Duplicate Component Models",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "extra_pin_display_mode",
        "Extra Pin Found in Component Display Mode",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "hidden_pin_mismatch",
        "Mismatched Hidden Pin Connections",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "pin_visibility_mismatch",
        "Mismatched Pin Visibility",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "missing_model_params",
        "Missing Component Model Parameters",
        ER,
        false,
    ),
    chk("Violations Associated with Components", "missing_models", "Missing Component Models", WA, false),
    chk(
        "Violations Associated with Components",
        "missing_pin_display_mode",
        "Missing Pin Found in Component Display Mode",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "models_other_location",
        "Models Found in Different Model Locations",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Components",
        "unconnected_pin",
        "Pins not connected to a net",
        WA,
        true,
    ),
    chk(
        "Violations Associated with Components",
        "duplicate_entries",
        "Sheet Symbol with Duplicate Entries",
        ER,
        false,
    ),
    chk("Violations Associated with Components", "undesignated_parts", "Un-Designated Parts", ER, false),
    chk(
        "Violations Associated with Components",
        "unused_subpart",
        "Unused Sub-Part in Component",
        WA,
        false,
    ),
    // From the standard table.
    chk(
        "Violations Associated with Documents",
        "ambiguous_sheet_path",
        "Ambiguous Device Sheet Path Resolution",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Documents",
        "circular_dependency",
        "Circular Document Dependency",
        FA,
        true,
    ),
    chk(
        "Violations Associated with Documents",
        "missing_child_sheet",
        "Missing child sheet for sheet symbol",
        ER,
        true,
    ),
    chk(
        "Violations Associated with Documents",
        "multiple_top_level",
        "Multiple Top-Level Documents",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Documents",
        "port_not_linked",
        "Port not linked to parent sheet symbol",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Documents",
        "entry_not_linked",
        "Sheet Entry not linked to child sheet",
        ER,
        false,
    ),
    chk("Violations Associated with Documents", "sheet_names_clash", "Sheet Names Clash", ER, false),
    // From the standard table.
    chk(
        "Violations Associated with Harnesses",
        "harness_conflicting_def",
        "Conflicting Harness Definition",
        FA,
        false,
    ),
    chk(
        "Violations Associated with Harnesses",
        "harness_connector_syntax",
        "Harness Connector Type Syntax Error",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Harnesses",
        "harness_invalid_connection",
        "Invalid Connection to a Harness Connector",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Harnesses",
        "harness_missing_type",
        "Missing Harness Type on Harness",
        FA,
        false,
    ),
    chk(
        "Violations Associated with Harnesses",
        "harness_multiple_types",
        "Multiple Harness Types on Harness",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Harnesses",
        "harness_unconnected_entry",
        "Unconnected Harness Entry",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Harnesses",
        "harness_unknown_type",
        "Unknown Harness Type",
        FA,
        false,
    ),
    // The first eleven rows are from the reference data, the rest is estimated.
    chk(
        "Violations Associated with Nets",
        "hidden_net_to_sheet",
        "Adding hidden net to sheet",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Nets",
        "hidden_items_to_net",
        "Adding Items from hidden net to net",
        WA,
        false,
    ),
    chk("Violations Associated with Nets", "bus_on_harness", "Bus Object on a Harness", ER, false),
    chk(
        "Violations Associated with Nets",
        "diffpair_polarity",
        "Differential Pair Net Connection Polarity Inversed",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Nets",
        "diffpair_unconnected",
        "Differential Pair Net Unconnected To Differential Pair Pin",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Nets",
        "diffpair_improper",
        "Differential Pair Unproperly Connected to Device",
        ER,
        false,
    ),
    chk("Violations Associated with Nets", "duplicate_nets", "Duplicate Nets", ER, false),
    chk(
        "Violations Associated with Nets",
        "external_net_names",
        "External and Schematic Net Names are Unsynchronized",
        ER,
        false,
    ),
    chk("Violations Associated with Nets", "floating_label", "Floating net labels", WA, true),
    chk("Violations Associated with Nets", "floating_power", "Floating power objects", WA, false),
    chk(
        "Violations Associated with Nets",
        "power_scope_changes",
        "Global Power-Object scope changes",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Nets",
        "floating_input_pins",
        "Nets Containing Floating Input Pins",
        ER,
        false,
    ),
    chk(
        "Violations Associated with Nets",
        "net_with_multiple_names",
        "Nets with multiple names",
        WA,
        true,
    ),
    chk("Violations Associated with Nets", "undriven_input", "Nets with no driving source", ER, true),
    chk("Violations Associated with Nets", "single_pin_net", "Nets with only one pin", WA, true),
    chk(
        "Violations Associated with Nets",
        "connection_problems",
        "Nets with possible connection problems",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Nets",
        "unpowered_power_pin",
        "Power pin with no power source",
        ER,
        true,
    ),
    chk(
        "Violations Associated with Nets",
        "duplicate_ports",
        "Sheets containing duplicate ports",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Nets",
        "multiple_drivers",
        "Signals with multiple drivers",
        ER,
        false,
    ),
    chk("Violations Associated with Nets", "signal_no_driver", "Signals with no driver", ER, false),
    chk("Violations Associated with Nets", "signal_no_load", "Signals with no load", WA, false),
    chk(
        "Violations Associated with Nets",
        "unconnected_objects",
        "Unconnected objects in net",
        WA,
        false,
    ),
    chk("Violations Associated with Nets", "unconnected_wires", "Unconnected wires", ER, false),
    chk(
        "Violations Associated with Parameters",
        "param_different_types",
        "Same Parameter Containing Different Types",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Parameters",
        "param_different_values",
        "Same Parameter Containing Different Values",
        WA,
        false,
    ),
    chk(
        "Violations Associated with Parameters",
        "param_missing",
        "Parameter Missing from Some Parts",
        NR,
        false,
    ),
    chk("Other Violations", "outside_sheet", "Object not completely within sheet boundaries", WA, false),
    chk("Other Violations", "off_grid", "Off-grid object", WA, false),
];

/// What to report when two connection types meet on one net (symmetric 17x17 table indexed by
/// `ConnType`), plus the levels of the other checks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ErcSettings {
    pub matrix: Vec<Vec<ErcLevel>>,
    pub unconnected_pin: ErcLevel,
    pub single_pin_net: ErcLevel,
    pub undriven_input: ErcLevel,
    pub unpowered_power_pin: ErcLevel,
    pub floating_label: ErcLevel,
    pub duplicate_designator: ErcLevel,
    pub net_with_multiple_names: ErcLevel,
    /// Levels of the other checks of `ERROR_CHECKS`, by id (a missing id = its standard level).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub other: BTreeMap<String, ErcLevel>,
    /// "Report Suppressed Violations in Messages Panel" (the ERC does not list suppressed
    /// violations yet; the option is stored).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub report_suppressed: bool,
}

impl Default for ErcSettings {
    fn default() -> Self {
        ErcSettings::standard()
    }
}

/// Pin types in `PinType` order.
const ALL_TYPES: [PinType; 8] = [
    PinType::Input,
    PinType::Output,
    PinType::Bidirectional,
    PinType::Passive,
    PinType::Power,
    PinType::OpenCollector,
    PinType::OpenEmitter,
    PinType::HiZ,
];

/// The standard Connection Matrix, row by row: each row lists the cells from its own column (the
/// diagonal) to the last one (`Unconnected`); N = No Report, W = Warning, E = Error. The values are
/// the colours of the matrix cells.
const STANDARD_ROWS: [&str; N_CONN] = [
    "NNNNNNNNNNNWNNNWW",
    "NWNNNNWWWNWNWNWN",
    "EENEEEENEWNEEWN",
    "NNNWEENNWNENWN",
    "NNNNNNNNNNNNN",
    "NNEENNWNENWN",
    "WEENNWNENWN",
    "NEEENNEENN",
    "ENEWNEEWW",
    "NEWNNEWN",
    "NWNENWN",
    "NWWWNN",
    "NNNWW",
    "EEWW",
    "NWW",
    "NW",
    "N",
];

impl ErcSettings {
    /// The standard settings. The Connection Matrix is the default table
    /// (`STANDARD_ROWS`); in short:
    /// - Two drivers on one net (Output with Output, Open Collector, Open Emitter, HiZ, Power) are an
    ///   error, an Output with an IO pin is a warning.
    /// - Passive pins never conflict.
    /// - Ports and sheet entries conflict by direction: an output pin on an Input Port is an error,
    ///   and an Unspecified port next to an input or output pin is a warning (declare its direction).
    /// - The `Unconnected` column is the level of a pin of that type with nothing connected.
    pub fn standard() -> ErcSettings {
        let mut matrix = vec![vec![ErcLevel::NoReport; N_CONN]; N_CONN];
        for (r, row) in STANDARD_ROWS.iter().enumerate() {
            for (k, ch) in row.chars().enumerate() {
                let level = match ch {
                    'W' => ErcLevel::Warning,
                    'E' => ErcLevel::Error,
                    'F' => ErcLevel::Fatal,
                    _ => ErcLevel::NoReport,
                };
                matrix[r][r + k] = level;
                matrix[r + k][r] = level;
            }
        }
        ErcSettings {
            matrix,
            unconnected_pin: ErcLevel::Warning,
            single_pin_net: ErcLevel::Warning,
            undriven_input: ErcLevel::Error,
            unpowered_power_pin: ErcLevel::Error,
            floating_label: ErcLevel::Warning,
            duplicate_designator: ErcLevel::Error,
            net_with_multiple_names: ErcLevel::Warning,
            other: BTreeMap::new(),
            report_suppressed: false,
        }
    }

    /// Level of the cell of two connection types.
    pub fn cell(&self, a: ConnType, b: ConnType) -> ErcLevel {
        self.matrix
            .get(a.index())
            .and_then(|row| row.get(b.index()))
            .copied()
            .unwrap_or(ErcLevel::NoReport)
    }

    /// Sets the cell of `a` / `b`, both ways (the table stays symmetric).
    pub fn set_conn_cell(&mut self, a: ConnType, b: ConnType, level: ErcLevel) {
        self.fit_matrix();
        self.matrix[a.index()][b.index()] = level;
        self.matrix[b.index()][a.index()] = level;
    }

    /// Clicking a cell: the next level of `cycle_level`.
    pub fn cycle_cell(&mut self, a: ConnType, b: ConnType) {
        let next = cycle_level(self.cell(a, b));
        self.set_conn_cell(a, b, next);
    }

    pub fn pair(&self, a: PinType, b: PinType) -> ErcLevel {
        self.cell(ConnType::from_pin(a), ConnType::from_pin(b))
    }

    /// Sets the cell of the pair of pin types `a` / `b`, both ways.
    pub fn set_cell(&mut self, a: PinType, b: PinType, level: ErcLevel) {
        self.set_conn_cell(ConnType::from_pin(a), ConnType::from_pin(b), level);
    }

    /// Puts the standard level back into the pair `a` / `b`.
    pub fn reset_cell(&mut self, a: PinType, b: PinType) {
        let level = ErcSettings::standard().pair(a, b);
        self.set_cell(a, b, level);
    }

    /// Every per-check level of the performed checks with its name (the names of `set_check_level`).
    pub fn checks(&self) -> [(&'static str, ErcLevel); 7] {
        [
            ("unconnected_pin", self.unconnected_pin),
            ("single_pin_net", self.single_pin_net),
            ("undriven_input", self.undriven_input),
            ("unpowered_power_pin", self.unpowered_power_pin),
            ("floating_label", self.floating_label),
            ("duplicate_designator", self.duplicate_designator),
            ("net_with_multiple_names", self.net_with_multiple_names),
        ]
    }

    /// Level of a check of `ERROR_CHECKS` by id (a field check or a stored one); `None` for an unknown id.
    pub fn check_level(&self, name: &str) -> Option<ErcLevel> {
        if let Some((_, l)) = self.checks().iter().find(|(n, _)| *n == name) {
            return Some(*l);
        }
        let c = ERROR_CHECKS.iter().find(|c| c.id == name)?;
        Some(self.other.get(name).copied().unwrap_or(c.default))
    }

    /// Level of a check by id; an unknown id is No Report.
    pub fn level_of(&self, name: &str) -> ErcLevel {
        self.check_level(name).unwrap_or(ErcLevel::NoReport)
    }

    /// Sets the level of one check by id; false when the id is unknown.
    pub fn set_check_level(&mut self, name: &str, level: ErcLevel) -> bool {
        let slot = match name {
            "unconnected_pin" => &mut self.unconnected_pin,
            "single_pin_net" => &mut self.single_pin_net,
            "undriven_input" => &mut self.undriven_input,
            "unpowered_power_pin" => &mut self.unpowered_power_pin,
            "floating_label" => &mut self.floating_label,
            "duplicate_designator" => &mut self.duplicate_designator,
            "net_with_multiple_names" => &mut self.net_with_multiple_names,
            _ => {
                let Some(c) = ERROR_CHECKS.iter().find(|c| c.id == name) else { return false };
                if level == c.default {
                    self.other.remove(name);
                } else {
                    self.other.insert(name.to_string(), level);
                }
                return true;
            }
        };
        *slot = level;
        true
    }

    /// Puts every check level (and the suppressed-violations option) back to its standard value;
    /// the matrix is not touched.
    pub fn reset_check_levels(&mut self) {
        let std = ErcSettings::standard();
        self.unconnected_pin = std.unconnected_pin;
        self.single_pin_net = std.single_pin_net;
        self.undriven_input = std.undriven_input;
        self.unpowered_power_pin = std.unpowered_power_pin;
        self.floating_label = std.floating_label;
        self.duplicate_designator = std.duplicate_designator;
        self.net_with_multiple_names = std.net_with_multiple_names;
        self.other.clear();
        self.report_suppressed = false;
    }

    /// Puts the standard Connection Matrix back (the check levels are not touched).
    pub fn reset_matrix(&mut self) {
        self.matrix = ErcSettings::standard().matrix;
    }

    /// Makes the table 17 x 17. A table saved by an older build (8 x 8, rows and columns in `PinType`
    /// order) keeps its pin cells; the new cells (ports, entries, Unconnected) take the standard level.
    pub fn fit_matrix(&mut self) {
        if self.matrix.len() == N_CONN && self.matrix.iter().all(|r| r.len() == N_CONN) {
            return;
        }
        let old = std::mem::take(&mut self.matrix);
        let mut m = ErcSettings::standard().matrix;
        if old.len() == ALL_TYPES.len() {
            for &a in &ALL_TYPES {
                for &b in &ALL_TYPES {
                    if let Some(l) = old.get(a as usize).and_then(|r| r.get(b as usize)) {
                        m[ConnType::from_pin(a).index()][ConnType::from_pin(b).index()] = *l;
                    }
                }
            }
        }
        self.matrix = m;
    }
}

/// The project's ERC settings: its own table when it has one (`Project::erc_matrix`), else the
/// standard ones. Editing goes through `set_cell`, `set_check_level` and `reset_erc_matrix`.
impl Project {
    pub fn erc_settings(&self) -> ErcSettings {
        let mut s = self.erc_matrix.clone().unwrap_or_else(ErcSettings::standard);
        s.fit_matrix();
        s
    }

    /// Drops the project's table: the standard settings apply again.
    pub fn reset_erc_matrix(&mut self) {
        self.erc_matrix = None;
    }
}

/// Pin type from its name (`Input`, `Open collector`, `OpenCollector`, `hiz`, ...); case, spaces,
/// hyphens and underscores are ignored.
pub fn parse_pin_type(s: &str) -> Option<PinType> {
    let key: String = s.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).collect::<String>().to_ascii_lowercase();
    ALL_TYPES
        .iter()
        .copied()
        .find(|&t| type_name(t).replace([' ', '-'], "").to_ascii_lowercase() == key)
        .or(match key.as_str() {
            "bidir" => Some(PinType::Bidirectional),
            "oc" => Some(PinType::OpenCollector),
            "oe" => Some(PinType::OpenEmitter),
            "tristate" => Some(PinType::HiZ),
            _ => None,
        })
}

/// Level from its name (`NoReport`, `No Report`, `Warning`, `Error`, `Fatal`); case-insensitive.
pub fn parse_level(s: &str) -> Option<ErcLevel> {
    let key: String = s.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).collect::<String>().to_ascii_lowercase();
    match key.as_str() {
        "noreport" | "none" | "off" => Some(ErcLevel::NoReport),
        "warning" => Some(ErcLevel::Warning),
        "error" => Some(ErcLevel::Error),
        "fatal" => Some(ErcLevel::Fatal),
        _ => None,
    }
}

pub fn level_name(l: ErcLevel) -> &'static str {
    match l {
        ErcLevel::NoReport => "NoReport",
        ErcLevel::Warning => "Warning",
        ErcLevel::Error => "Error",
        ErcLevel::Fatal => "Fatal",
    }
}

/// Pin types in matrix order (rows and columns of `ErcSettings::matrix`).
pub fn pin_types() -> [PinType; 8] {
    ALL_TYPES
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ErcViolation {
    pub level: ErcLevel,
    pub message: String,
    pub at: Option<SchLocation>,
    /// Id of the check that made the report (`ERROR_CHECKS`), so a No ERC marker can suppress some checks only.
    #[serde(default)]
    pub check: String,
}

/// Runs every check. No-ERC markers in the project's sheets suppress reports at their position.
pub fn check(project: &Project, netlist: &Netlist, settings: &ErcSettings) -> Vec<ErcViolation> {
    let mut out = vec![];
    // Net-tie components sit across two nets on purpose: their pins take no part in the pin-type checks.
    let ties: HashSet<u64> = netlist.components.iter().filter(|c| c.net_tie).map(|c| c.part_uid).collect();
    let ports = sheet_ports(project);
    for full in &netlist.nets {
        let net = &without_ties(full, &ties);
        pin_pair_conflicts(net, ports.get(&net.name).map(|v| v.as_slice()).unwrap_or(&[]), settings, &mut out);
        if full.pins.len() == 1 && !full.has_power_port {
            let p = &full.pins[0];
            report(
                &mut out,
                "single_pin_net",
                settings.single_pin_net,
                format!("Net {} is connected to one pin only: {}", net.name, pin_label(p)),
                at_pin(p),
            );
        }
        let inputs: Vec<&PinRef> = net.pins.iter().filter(|p| p.ptype == PinType::Input).collect();
        if let Some(first) = inputs.first() {
            if !net.has_power_port && !net.pins.iter().any(|p| drives(p.ptype)) {
                let labels: Vec<String> = inputs.iter().map(|p| pin_label(p)).collect();
                report(
                    &mut out,
                    "undriven_input",
                    settings.undriven_input,
                    format!("Net {} has input pins but no driver: {}", net.name, labels.join(", ")),
                    at_pin(first),
                );
            }
        }
        // A Power pin is powered by a power port or an Output pin on the net. Power pins also
        // drive each other (a rail shared by several power pins is accepted), so only a lone
        // Power pin on a net with no other source is reported.
        let powers: Vec<&PinRef> = net.pins.iter().filter(|p| p.ptype == PinType::Power).collect();
        let has_output = net.pins.iter().any(|p| p.ptype == PinType::Output);
        if powers.len() == 1 && !net.has_power_port && !has_output {
            let p = powers[0];
            report(
                &mut out,
                "unpowered_power_pin",
                settings.unpowered_power_pin,
                format!("Power pin {} is not powered: net {} has no power port or output driver", pin_label(p), net.name),
                at_pin(p),
            );
        }
    }
    // A part of a multi-part component with no connections is reported once, as a whole (an informational
    // warning: the lowest level there is), not pin by pin.
    let idle = |p: &PinRef| p.unit != 0 && netlist.idle_units.iter().any(|(uid, unit, _)| *uid == p.part_uid && *unit == p.unit);
    for p in netlist.unconnected.iter().filter(|p| !idle(p)) {
        // The Unconnected column of the matrix can raise the level of its pin type; the check level is the floor.
        let level = settings.unconnected_pin.max(settings.cell(ConnType::from_pin(p.ptype), ConnType::Unconnected));
        report(
            &mut out,
            "unconnected_pin",
            level,
            format!("Pin {} is not connected to any net", pin_label(p)),
            at_pin(p),
        );
    }
    for (uid, unit, label) in &netlist.idle_units {
        let first = netlist.unconnected.iter().find(|p| p.part_uid == *uid && p.unit == *unit);
        report(
            &mut out,
            "unconnected_pin",
            settings.unconnected_pin.min(ErcLevel::Warning),
            format!("{label} has no connections"),
            first.and_then(at_pin),
        );
    }
    for (name, loc) in &netlist.floating {
        report(
            &mut out,
            "floating_label",
            settings.floating_label,
            format!("Label or port {name} is not connected to anything"),
            Some(loc.clone()),
        );
    }
    for (text, loc) in &netlist.warnings {
        if text.starts_with("Net has names") || text.starts_with(super::hier::SAME_NAME_WARNING) {
            report(&mut out, "net_with_multiple_names", settings.net_with_multiple_names, text.clone(), loc.clone());
        } else if text.contains("which is not in the project") {
            report(
                &mut out,
                "missing_child_sheet",
                settings.level_of("missing_child_sheet"),
                text.clone(),
                loc.clone(),
            );
        } else if text.contains("which is above it in the hierarchy") {
            report(
                &mut out,
                "circular_dependency",
                settings.level_of("circular_dependency"),
                text.clone(),
                loc.clone(),
            );
        }
    }
    duplicate_designators(project, settings, &mut out);

    // No-ERC: drop anything reported within one unit of a marker on the same document. A marker with a `suppress`
    // list drops only the reports of those checks; an empty list drops them all.
    type Markers<'a> = HashMap<u64, Vec<(&'a [f32; 2], &'a [String])>>;
    let mut markers: Markers = HashMap::new();
    for doc in &project.docs {
        if let DocKind::Sheet(s) = &doc.kind {
            markers.insert(doc.id, s.no_ercs.iter().map(|n| (&n.pos, n.suppress.as_slice())).collect());
        }
    }
    out.retain(|v| match &v.at {
        Some(loc) => !markers
            .get(&loc.doc)
            .is_some_and(|ms| ms.iter().any(|(p, suppress)| dist(**p, loc.pos) <= 1.0 && suppresses(suppress, &v.check))),
        None => true,
    });
    out
}

/// Whether a No ERC marker with `suppress` (check ids; empty = all) hides a report of check `check`.
pub fn suppresses(suppress: &[String], check: &str) -> bool {
    suppress.is_empty() || suppress.iter().any(|c| c == check)
}

/// The net without the pins of net-tie parts (`ties` = their part uids).
fn without_ties(net: &NlNet, ties: &HashSet<u64>) -> NlNet {
    if ties.is_empty() {
        return net.clone();
    }
    NlNet {
        pins: net.pins.iter().filter(|p| !ties.contains(&p.part_uid)).cloned().collect(),
        ..net.clone()
    }
}

/// Output-type pins: a pin that sources the net.
fn drives(t: PinType) -> bool {
    matches!(
        t,
        PinType::Output | PinType::Bidirectional | PinType::Power | PinType::OpenCollector | PinType::OpenEmitter
    )
}

/// A port of a sheet seen from a net of the same name.
struct PortItem {
    ty: ConnType,
    label: String,
    at: SchLocation,
}

/// Ports of every sheet by name: flat designs join a net to the ports that carry its name.
/// (Sheet entries are not looked up: their net is the one of the wire in the parent sheet, which
/// the netlist does not report per entry, so the Sheet Entry rows of the matrix are stored only.)
fn sheet_ports(project: &Project) -> HashMap<String, Vec<PortItem>> {
    let mut out: HashMap<String, Vec<PortItem>> = HashMap::new();
    for doc in &project.docs {
        let DocKind::Sheet(s) = &doc.kind else { continue };
        for p in &s.ports {
            out.entry(p.name.clone()).or_default().push(PortItem {
                ty: ConnType::from_port(p.io),
                label: format!("port {} on {}", p.name, doc.name),
                at: SchLocation { doc: doc.id, pos: p.pos },
            });
        }
    }
    out
}

/// One report per net and conflicting type pair, naming the pins and ports involved.
fn pin_pair_conflicts(net: &NlNet, ports: &[PortItem], settings: &ErcSettings, out: &mut Vec<ErcViolation>) {
    struct Item {
        ty: ConnType,
        label: String,
        at: Option<SchLocation>,
    }
    let mut items: Vec<Item> = net
        .pins
        .iter()
        .map(|p| Item {
            ty: ConnType::from_pin(p.ptype),
            label: pin_label(p),
            at: at_pin(p),
        })
        .collect();
    items.extend(ports.iter().map(|p| Item {
        ty: p.ty,
        label: p.label.clone(),
        at: Some(p.at.clone()),
    }));
    let n = CONN_TYPES.len() - 1; // "Unconnected" is not a kind of object on a net
    for (i, &ta) in CONN_TYPES[..n].iter().enumerate() {
        for &tb in &CONN_TYPES[i..n] {
            let level = settings.cell(ta, tb);
            if level == ErcLevel::NoReport {
                continue;
            }
            let a: Vec<&Item> = items.iter().filter(|p| p.ty == ta).collect();
            let b: Vec<&Item> = if ta == tb { vec![] } else { items.iter().filter(|p| p.ty == tb).collect() };
            let conflict = if ta == tb { a.len() >= 2 } else { !a.is_empty() && !b.is_empty() };
            if !conflict {
                continue;
            }
            let labels: Vec<&str> = a.iter().chain(b.iter()).map(|p| p.label.as_str()).collect();
            let what = match (ta.pin_type(), tb.pin_type()) {
                (Some(x), Some(_)) if ta == tb => format!("two {} pins", type_name(x)),
                (Some(x), Some(y)) => format!("{} and {} pins", type_name(x), type_name(y)),
                _ if ta == tb => format!("two {} items", ta.name()),
                _ => format!("{} and {} items", ta.name(), tb.name()),
            };
            report(
                out,
                "pin_conflict",
                level,
                format!("Net {} has conflicting {}: {}", net.name, what, labels.join(", ")),
                a.first().and_then(|p| p.at.clone()),
            );
        }
    }
}

/// Designators used by more than one component of the project, on any of its schematics. Parts of one
/// multi-part component share a designator and count as one component (see below).
fn duplicate_designators(project: &Project, settings: &ErcSettings, out: &mut Vec<ErcViolation>) {
    // A multi-part component (its parts share a group) counts once, on whichever sheet it is; the other parts of
    // an ungrouped symbol are told apart by their unit number.
    let mut seen: BTreeMap<(String, u8), Vec<SchLocation>> = BTreeMap::new();
    let mut groups: HashSet<u64> = HashSet::new();
    for doc in &project.docs {
        let DocKind::Sheet(s) = &doc.kind else { continue };
        for p in &s.parts {
            if p.designator.is_empty() || s.is_power(p) {
                continue;
            }
            let key = if p.group != 0 {
                if !groups.insert(p.group) {
                    continue;
                }
                (p.designator.clone(), 0)
            } else {
                (p.designator.clone(), p.part)
            };
            seen.entry(key).or_default().push(SchLocation { doc: doc.id, pos: p.pos });
        }
    }
    for ((des, unit), locs) in seen {
        if locs.len() < 2 {
            continue;
        }
        let unit_note = if unit > 0 { format!(" (unit {unit})") } else { String::new() };
        report(
            out,
            "duplicate_designator",
            settings.duplicate_designator,
            format!("Duplicate designator {des}{unit_note} on {} parts", locs.len()),
            locs.get(1).cloned(),
        );
    }
}

fn report(out: &mut Vec<ErcViolation>, check: &str, level: ErcLevel, message: String, at: Option<SchLocation>) {
    if level != ErcLevel::NoReport {
        out.push(ErcViolation {
            level,
            message,
            at,
            check: check.to_string(),
        });
    }
}

fn at_pin(p: &PinRef) -> Option<SchLocation> {
    Some(SchLocation { doc: p.doc, pos: p.pos })
}

fn pin_label(p: &PinRef) -> String {
    if p.pin_name.is_empty() {
        format!("{} pin {}", p.designator, p.pin)
    } else {
        format!("{} pin {} ({})", p.designator, p.pin, p.pin_name)
    }
}

pub fn type_name(t: PinType) -> &'static str {
    match t {
        PinType::Input => "Input",
        PinType::Output => "Output",
        PinType::Bidirectional => "Bidirectional",
        PinType::Passive => "Passive",
        PinType::Power => "Power",
        PinType::OpenCollector => "Open collector",
        PinType::OpenEmitter => "Open emitter",
        PinType::HiZ => "Hi-Z",
    }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, NoErc, Part, Sheet};

    fn pin(des: &str, num: &str, ptype: PinType, doc: u64, pos: [f32; 2]) -> PinRef {
        PinRef {
            part_uid: 0,
            unit: 0,
            designator: des.into(),
            pin: num.into(),
            pin_name: String::new(),
            ptype,
            doc,
            pos,
        }
    }

    fn net(name: &str, pins: Vec<PinRef>, has_power_port: bool) -> NlNet {
        NlNet {
            name: name.into(),
            named: true,
            pins,
            has_power_port,
        }
    }

    fn part(des: &str, unit: u8) -> Part {
        Part {
            uid: 0,
            symbol: "Resistor".into(),
            pos: [0.0, 0.0],
            rot: 0,
            designator: des.into(),
            value: String::new(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: unit,
            params: vec![],
            ..Default::default()
        }
    }

    /// One schematic document with id 1 holding `sheet`.
    fn project(sheet: Sheet) -> Project {
        let mut p = Project::new("Test".into());
        p.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(sheet)),
        });
        p
    }

    fn netlist(nets: Vec<NlNet>) -> Netlist {
        Netlist { nets, ..Default::default() }
    }

    fn run(nl: &Netlist, p: &Project) -> Vec<ErcViolation> {
        check(p, nl, &ErcSettings::standard())
    }

    fn msgs(v: &[ErcViolation]) -> Vec<String> {
        v.iter().map(|x| x.message.clone()).collect()
    }

    #[test]
    fn standard_matrix_is_symmetric_and_documented_pairs_hold() {
        // The table is 17 x 17 and follows the standard matrix, so the
        // pairs Output-HiZ, Power-OpenCollector, Power-OpenEmitter and OpenCollector-OpenEmitter changed.
        let s = ErcSettings::standard();
        assert_eq!(s.matrix.len(), N_CONN);
        for row in &s.matrix {
            assert_eq!(row.len(), N_CONN);
        }
        for a in 0..N_CONN {
            for b in 0..N_CONN {
                assert_eq!(s.matrix[a][b], s.matrix[b][a], "asymmetric at {a},{b}");
            }
        }
        use ErcLevel::*;
        use PinType::*;
        assert_eq!(s.pair(Output, Output), Error);
        assert_eq!(s.pair(Output, Power), Error);
        assert_eq!(s.pair(Output, OpenCollector), Error);
        assert_eq!(s.pair(Output, OpenEmitter), Error);
        assert_eq!(s.pair(Output, HiZ), Error);
        assert_eq!(s.pair(OpenCollector, OpenEmitter), Warning);
        assert_eq!(s.pair(Power, OpenCollector), Error);
        assert_eq!(s.pair(Power, OpenEmitter), Error);
        assert_eq!(s.pair(Bidirectional, Output), Warning);
        assert_eq!(s.pair(Input, Output), NoReport);
        assert_eq!(s.pair(Passive, Output), NoReport);
        assert_eq!(s.pair(Power, Power), NoReport);
        assert_eq!(s.pair(OpenCollector, OpenCollector), NoReport);
    }

    #[test]
    fn standard_connection_matrix_has_the_reference_cells() {
        let s = ErcSettings::standard();
        use ConnType::*;
        use ErcLevel::*;
        assert_eq!(CONN_TYPES.len(), 17);
        assert_eq!(s.cell(InputPin, UnspecifiedPort), Warning);
        assert_eq!(s.cell(OutputPin, InputPort), Error);
        assert_eq!(s.cell(InputPort, OutputPin), Error);
        assert_eq!(s.cell(OutputSheetEntry, OutputSheetEntry), Error);
        assert_eq!(s.cell(InputPin, Unconnected), Warning);
        assert_eq!(s.cell(PassivePin, Unconnected), NoReport);
        assert_eq!(s.cell(Unconnected, Unconnected), NoReport);
        // No cell is Fatal by default; both triangles agree.
        assert!(s.matrix.iter().flatten().all(|l| *l != Fatal));
    }

    #[test]
    fn clicking_a_cell_cycles_the_level_both_ways() {
        let mut s = ErcSettings::standard();
        use ConnType::*;
        use ErcLevel::*;
        assert_eq!(s.cell(InputPin, InputPin), NoReport);
        let seen: Vec<ErcLevel> = (0..4)
            .map(|_| {
                s.cycle_cell(InputPort, OutputPin);
                s.cell(OutputPin, InputPort)
            })
            .collect();
        // The cell started at Error: Fatal, No Report, Warning, Error.
        assert_eq!(seen, vec![Fatal, NoReport, Warning, Error]);
    }

    #[test]
    fn a_port_on_a_net_takes_part_in_the_matrix() {
        // An Output pin on the net of an Input port: Error in the standard matrix, silent when set to No Report.
        let mut sheet = Sheet::default();
        sheet.ports.push(crate::model::Port {
            locked: false,
            pos: [5.0, 5.0],
            name: "SIG".into(),
            io: PortIo::Input,
            rot: 0,
            width: 40.0,
            style: None,
        });
        let p = project(sheet);
        let nl = netlist(vec![net(
            "SIG",
            vec![pin("U1", "1", PinType::Output, 1, [0.0, 0.0]), pin("U2", "1", PinType::Input, 1, [9.0, 0.0])],
            false,
        )]);
        let v = check(&p, &nl, &ErcSettings::standard());
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
        assert_eq!(v[0].level, ErcLevel::Error);
        assert!(v[0].message.contains("Input Port") && v[0].message.contains("port SIG"), "{}", v[0].message);
        let mut s = ErcSettings::standard();
        s.set_conn_cell(ConnType::OutputPin, ConnType::InputPort, ErcLevel::Warning);
        assert_eq!(check(&p, &nl, &s)[0].level, ErcLevel::Warning);
        s.set_conn_cell(ConnType::OutputPin, ConnType::InputPort, ErcLevel::NoReport);
        assert!(check(&p, &nl, &s).is_empty());
    }

    #[test]
    fn unconnected_column_can_raise_the_level() {
        let mut nl = netlist(vec![]);
        nl.unconnected.push(pin("R1", "1", PinType::Passive, 1, [0.0, 0.0]));
        let p = project(Sheet::default());
        assert_eq!(check(&p, &nl, &ErcSettings::standard())[0].level, ErcLevel::Warning);
        let mut s = ErcSettings::standard();
        s.set_conn_cell(ConnType::PassivePin, ConnType::Unconnected, ErcLevel::Fatal);
        assert_eq!(check(&p, &nl, &s)[0].level, ErcLevel::Fatal);
    }

    #[test]
    fn an_old_8x8_table_is_widened_and_other_levels_are_stored() {
        let mut old = ErcSettings::standard();
        old.matrix = vec![vec![ErcLevel::NoReport; 8]; 8];
        old.matrix[PinType::Input as usize][PinType::Output as usize] = ErcLevel::Fatal;
        old.matrix[PinType::Output as usize][PinType::Input as usize] = ErcLevel::Fatal;
        let mut p = project(Sheet::default());
        p.erc_matrix = Some(old);
        let s = p.erc_settings();
        assert_eq!(s.matrix.len(), N_CONN);
        assert_eq!(s.pair(PinType::Input, PinType::Output), ErcLevel::Fatal);
        assert_eq!(s.cell(ConnType::InputPin, ConnType::UnspecifiedPort), ErcLevel::Warning);
        let mut s = ErcSettings::standard();
        assert_eq!(s.check_level("circular_dependency"), Some(ErcLevel::Fatal));
        assert!(s.set_check_level("circular_dependency", ErcLevel::Warning));
        assert_eq!(s.check_level("circular_dependency"), Some(ErcLevel::Warning));
        assert!(s.set_check_level("circular_dependency", ErcLevel::Fatal));
        assert!(s.other.is_empty(), "the standard level is not stored");
        assert!(!s.set_check_level("no_such_check", ErcLevel::Error));
        assert_eq!(parse_conn_type("input sheet entry"), Some(ConnType::InputSheetEntry));
        assert_eq!(parse_conn_type("OpenCollector"), Some(ConnType::OpenCollectorPin));
    }

    #[test]
    fn error_check_ids_are_unique_and_the_seven_fields_are_listed() {
        let mut ids: Vec<&str> = ERROR_CHECKS.iter().map(|c| c.id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(n, ids.len());
        let s = ErcSettings::standard();
        for (name, level) in s.checks() {
            let c = ERROR_CHECKS.iter().find(|c| c.id == name).unwrap_or_else(|| panic!("{name} missing"));
            assert!(c.run);
            assert_eq!(c.default, level);
        }
    }

    #[test]
    fn correct_net_is_silent() {
        let p = project(Sheet::default());
        let nl = netlist(vec![
            net(
                "SIG",
                vec![
                    pin("U1", "1", PinType::Output, 1, [0.0, 0.0]),
                    pin("U2", "2", PinType::Input, 1, [5.0, 0.0]),
                    pin("R1", "1", PinType::Passive, 1, [9.0, 0.0]),
                ],
                false,
            ),
            net("VCC", vec![pin("U2", "8", PinType::Power, 1, [5.0, 5.0])], true),
        ]);
        assert!(run(&nl, &p).is_empty(), "{:?}", msgs(&run(&nl, &p)));
    }

    #[test]
    fn net_tie_pins_make_no_pin_type_conflict() {
        let p = project(Sheet::default());
        // T1 is a net-tie: its pin 1 (an output) sits on DGND with the output of REG; that is a conflict
        // for any other part, but not for the tie.
        let mut tie_pin = pin("T1", "1", PinType::Output, 1, [0.0, 0.0]);
        tie_pin.part_uid = 7;
        let mut nl = netlist(vec![net("DGND", vec![tie_pin.clone(), pin("REG", "3", PinType::Output, 1, [4.0, 0.0])], false)]);
        assert!(
            run(&nl, &p).iter().any(|v| v.level == ErcLevel::Error),
            "without the net-tie flag: Output-Output"
        );
        nl.components.push(crate::netlist::NlComponent {
            part_uid: 7,
            designator: "T1".into(),
            net_tie: true,
            ..Default::default()
        });
        assert!(run(&nl, &p).is_empty(), "{:?}", msgs(&run(&nl, &p)));
        // A lone pin of a tie is still reported: its other side is open.
        let mut lone = netlist(vec![net("AGND", vec![tie_pin], false)]);
        lone.components.push(crate::netlist::NlComponent {
            part_uid: 7,
            designator: "T1".into(),
            net_tie: true,
            ..Default::default()
        });
        assert!(msgs(&run(&lone, &p)).iter().any(|m| m.contains("connected to one pin only")));
    }

    #[test]
    fn output_output_conflict_names_both_pins() {
        let p = project(Sheet::default());
        let nl = netlist(vec![net(
            "BUS",
            vec![pin("U1", "1", PinType::Output, 1, [0.0, 0.0]), pin("U2", "3", PinType::Output, 1, [4.0, 0.0])],
            false,
        )]);
        let v = run(&nl, &p);
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
        assert_eq!(v[0].level, ErcLevel::Error);
        assert!(v[0].message.contains("U1 pin 1") && v[0].message.contains("U2 pin 3"), "{}", v[0].message);
        assert_eq!(v[0].at, Some(SchLocation { doc: 1, pos: [0.0, 0.0] }));
    }

    #[test]
    fn unconnected_pin_fires_and_no_erc_suppresses_it() {
        let mut nl = netlist(vec![]);
        let loose = pin("U3", "4", PinType::Input, 1, [20.0, 20.0]);
        nl.unconnected.push(loose.clone());
        let v = run(&nl, &project(Sheet::default()));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].level, ErcLevel::Warning);
        assert_eq!(v[0].at, Some(SchLocation { doc: 1, pos: [20.0, 20.0] }));

        let mut sheet = Sheet::default();
        sheet.no_ercs.push(NoErc {
            color: None,
            locked: false,
            suppress: vec![],
            pos: [20.5, 20.0],
        });
        assert!(run(&nl, &project(sheet)).is_empty());
    }

    #[test]
    fn a_no_erc_with_a_check_list_hides_only_those_checks() {
        let mut nl = netlist(vec![]);
        nl.unconnected.push(pin("U3", "4", PinType::Input, 1, [20.0, 20.0]));
        let mut sheet = Sheet::default();
        sheet.no_ercs.push(NoErc {
            color: None,
            locked: false,
            suppress: vec!["single_pin_net".into()],
            pos: [20.5, 20.0],
        });
        assert_eq!(run(&nl, &project(sheet.clone())).len(), 1, "an unconnected pin is not in the list");
        sheet.no_ercs[0].suppress = vec!["unconnected_pin".into()];
        assert!(run(&nl, &project(sheet)).is_empty());
        assert!(suppresses(&[], "anything"));
    }

    #[test]
    fn single_pin_net_fires_unless_power_port() {
        let p = project(Sheet::default());
        let lone = netlist(vec![net("N1", vec![pin("R1", "2", PinType::Passive, 1, [1.0, 1.0])], false)]);
        let v = run(&lone, &p);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].level, ErcLevel::Warning);
        let with_port = netlist(vec![net("GND", vec![pin("R1", "2", PinType::Passive, 1, [1.0, 1.0])], true)]);
        assert!(run(&with_port, &p).is_empty());
    }

    #[test]
    fn undriven_input_fires_unless_driven() {
        let p = project(Sheet::default());
        let bad = netlist(vec![net(
            "EN",
            vec![pin("U2", "1", PinType::Input, 1, [0.0, 0.0]), pin("R1", "1", PinType::Passive, 1, [3.0, 0.0])],
            false,
        )]);
        let v = run(&bad, &p);
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
        assert_eq!(v[0].level, ErcLevel::Error);
        assert!(v[0].message.contains("U2 pin 1"));

        let good = netlist(vec![net(
            "EN",
            vec![
                pin("U2", "1", PinType::Input, 1, [0.0, 0.0]),
                pin("U4", "2", PinType::Input, 1, [3.0, 0.0]),
                pin("U3", "2", PinType::Output, 1, [6.0, 0.0]),
            ],
            false,
        )]);
        assert!(run(&good, &p).is_empty(), "{:?}", msgs(&run(&good, &p)));
    }

    #[test]
    fn unpowered_power_pin_fires_for_lone_power_pin() {
        let p = project(Sheet::default());
        let lone = netlist(vec![net(
            "VDD",
            vec![pin("U1", "8", PinType::Power, 1, [0.0, 0.0]), pin("R1", "1", PinType::Passive, 1, [3.0, 0.0])],
            false,
        )]);
        let v = run(&lone, &p);
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
        assert_eq!(v[0].level, ErcLevel::Error);

        // Two power pins source each other; an Output or a power port also powers the net.
        let two = netlist(vec![net(
            "VDD",
            vec![pin("U1", "8", PinType::Power, 1, [0.0, 0.0]), pin("U2", "8", PinType::Power, 1, [4.0, 0.0])],
            false,
        )]);
        assert!(run(&two, &p).is_empty());
        let with_out = netlist(vec![net(
            "VDD",
            vec![pin("U1", "8", PinType::Power, 1, [0.0, 0.0]), pin("REG", "3", PinType::Output, 1, [4.0, 0.0])],
            false,
        )]);
        // An Output pin on the net powers it, but Output-Power itself is a conflict (Error).
        let v = run(&with_out, &p);
        assert!(!msgs(&v).iter().any(|m| m.contains("is not powered")), "{:?}", msgs(&v));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].level, ErcLevel::Error);
        let with_port = netlist(vec![net("VDD", vec![pin("U1", "8", PinType::Power, 1, [0.0, 0.0])], true)]);
        assert!(run(&with_port, &p).is_empty());
    }

    #[test]
    fn floating_label_fires() {
        let mut nl = netlist(vec![]);
        nl.floating.push(("SPARE".into(), SchLocation { doc: 1, pos: [7.0, 7.0] }));
        let v = run(&nl, &project(Sheet::default()));
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].level, ErcLevel::Warning);
        assert!(v[0].message.contains("SPARE"));
        assert_eq!(v[0].at, Some(SchLocation { doc: 1, pos: [7.0, 7.0] }));
    }

    #[test]
    fn duplicate_designator_fires_but_units_do_not() {
        let mut dup = Sheet::default();
        dup.parts.push(part("R1", 0));
        dup.parts.push(part("R1", 0));
        let v = run(&netlist(vec![]), &project(dup));
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
        assert_eq!(v[0].level, ErcLevel::Error);

        let mut units = Sheet::default();
        units.parts.push(part("U1", 1));
        units.parts.push(part("U1", 2));
        assert!(run(&netlist(vec![]), &project(units)).is_empty());
    }

    /// A project with one schematic per entry of `sheets` (document ids 1, 2, ...).
    fn project_of(sheets: Vec<Sheet>) -> Project {
        let mut p = Project::new("Test".into());
        for (i, s) in sheets.into_iter().enumerate() {
            p.docs.push(Document {
                id: i as u64 + 1,
                name: format!("S{}.SchDoc", i + 1),
                kind: DocKind::Sheet(Box::new(s)),
            });
        }
        p
    }

    #[test]
    fn duplicate_designator_across_sheets_fires() {
        let mut a = Sheet::default();
        a.parts.push(part("R1", 0));
        let mut b = Sheet::default();
        b.parts.push(part("R1", 0));
        b.parts.push(part("R2", 0));
        let v = run(&netlist(vec![]), &project_of(vec![a, b]));
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
        assert_eq!(v[0].level, ErcLevel::Error);
        assert!(v[0].message.contains("R1"), "{}", v[0].message);
        assert_eq!(v[0].at.as_ref().map(|l| l.doc), Some(2), "reported at the second part");
    }

    #[test]
    fn multi_part_group_is_not_a_duplicate_even_across_sheets_with_one_part_each() {
        // Two parts of one component (group 7) on sheet A: not a duplicate.
        let mut a = Sheet::default();
        for (unit, group) in [(1, 7), (2, 7)] {
            let mut p = part("U1", unit);
            p.group = group;
            a.parts.push(p);
        }
        assert!(run(&netlist(vec![]), &project_of(vec![a.clone()])).is_empty());

        // A group on sheet B with the same designator is another component: one violation.
        let mut b = Sheet::default();
        let mut p = part("U1", 1);
        p.group = 9;
        b.parts.push(p);
        let v = run(&netlist(vec![]), &project_of(vec![a, b]));
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
    }

    #[test]
    fn multiple_names_warning_is_passed_through() {
        let mut nl = netlist(vec![]);
        nl.warnings
            .push(("Net has names A and B".into(), Some(SchLocation { doc: 1, pos: [2.0, 2.0] })));
        nl.warnings.push(("Sheet symbol child missing".into(), None));
        let v = run(&nl, &project(Sheet::default()));
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
        assert_eq!(v[0].level, ErcLevel::Warning);
        assert_eq!(v[0].message, "Net has names A and B");
    }

    #[test]
    fn no_erc_only_drops_nearby_reports() {
        let mut nl = netlist(vec![]);
        nl.floating.push(("NEAR".into(), SchLocation { doc: 1, pos: [10.0, 0.0] }));
        nl.floating.push(("FAR".into(), SchLocation { doc: 1, pos: [12.0, 0.0] }));
        // A marker on another document does not suppress anything here.
        nl.floating.push(("OTHER".into(), SchLocation { doc: 2, pos: [10.0, 0.0] }));
        let mut sheet = Sheet::default();
        sheet.no_ercs.push(NoErc {
            color: None,
            locked: false,
            suppress: vec![],
            pos: [10.5, 0.0],
        });
        let v = run(&nl, &project(sheet));
        let m = msgs(&v);
        assert!(!m.iter().any(|s| s.contains("NEAR")), "{m:?}");
        assert!(m.iter().any(|s| s.contains("FAR")), "{m:?}");
        assert!(m.iter().any(|s| s.contains("OTHER")), "{m:?}");
    }

    #[test]
    fn settings_level_no_report_turns_a_check_off() {
        let mut nl = netlist(vec![]);
        nl.floating.push(("SPARE".into(), SchLocation { doc: 1, pos: [0.0, 0.0] }));
        let mut s = ErcSettings::standard();
        s.floating_label = ErcLevel::NoReport;
        assert!(check(&project(Sheet::default()), &nl, &s).is_empty());
    }

    /// Input and Output on one net, driven by the Output: silent in the standard table.
    fn input_output_net() -> Netlist {
        netlist(vec![net(
            "D",
            vec![pin("U1", "1", PinType::Output, 1, [0.0, 0.0]), pin("U2", "2", PinType::Input, 1, [4.0, 0.0])],
            false,
        )])
    }

    #[test]
    fn changing_a_matrix_cell_changes_the_report() {
        let mut p = project(Sheet::default());
        let nl = input_output_net();
        assert!(check(&p, &nl, &p.erc_settings()).is_empty(), "standard table is silent here");

        // Set the Output/Input cell to Fatal: the table is symmetric, so both orders read it.
        let mut s = p.erc_settings();
        s.set_cell(PinType::Output, PinType::Input, ErcLevel::Fatal);
        p.erc_matrix = Some(s);
        let v = check(&p, &nl, &p.erc_settings());
        assert_eq!(v.len(), 1, "{:?}", msgs(&v));
        assert_eq!(v[0].level, ErcLevel::Fatal);
        assert!(v[0].message.contains("U1 pin 1") && v[0].message.contains("U2 pin 2"));
        assert_eq!(p.erc_settings().pair(PinType::Input, PinType::Output), ErcLevel::Fatal);

        // Reset the cell to its standard level: silent again.
        let mut s = p.erc_settings();
        s.reset_cell(PinType::Input, PinType::Output);
        p.erc_matrix = Some(s);
        assert!(check(&p, &nl, &p.erc_settings()).is_empty());
    }

    #[test]
    fn changing_a_check_level_changes_the_report_and_reset_restores_it() {
        let mut p = project(Sheet::default());
        let mut nl = netlist(vec![]);
        nl.floating.push(("SPARE".into(), SchLocation { doc: 1, pos: [0.0, 0.0] }));
        assert_eq!(check(&p, &nl, &p.erc_settings()).len(), 1);

        let mut s = p.erc_settings();
        assert!(s.set_check_level("floating_label", ErcLevel::Error));
        assert!(!s.set_check_level("no_such_check", ErcLevel::Error));
        p.erc_matrix = Some(s);
        let v = check(&p, &nl, &p.erc_settings());
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].level, ErcLevel::Error);

        p.reset_erc_matrix();
        assert!(p.erc_matrix.is_none());
        assert_eq!(check(&p, &nl, &p.erc_settings())[0].level, ErcLevel::Warning);
    }

    #[test]
    fn stored_table_is_optional_in_saved_files() {
        let mut p = project(Sheet::default());
        let text = serde_json::to_string(&p).unwrap();
        assert!(!text.contains("erc_matrix"), "default table is not written");
        let back: Project = serde_json::from_str(&text).unwrap();
        assert!(back.erc_matrix.is_none());
        p.erc_matrix = Some(ErcSettings::standard());
        let text = serde_json::to_string(&p).unwrap();
        let back: Project = serde_json::from_str(&text).unwrap();
        assert_eq!(back.erc_matrix, Some(ErcSettings::standard()));
    }

    #[test]
    fn names_parse_both_ways() {
        assert_eq!(parse_pin_type("Open collector"), Some(PinType::OpenCollector));
        assert_eq!(parse_pin_type("hi-z"), Some(PinType::HiZ));
        assert_eq!(parse_pin_type("bidir"), Some(PinType::Bidirectional));
        assert_eq!(parse_pin_type("nonsense"), None);
        assert_eq!(parse_level("no report"), Some(ErcLevel::NoReport));
        assert_eq!(parse_level("FATAL"), Some(ErcLevel::Fatal));
        assert_eq!(parse_level("loud"), None);
        for t in pin_types() {
            assert_eq!(parse_pin_type(type_name(t)), Some(t));
        }
    }
}
