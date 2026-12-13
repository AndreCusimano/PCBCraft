use crate::units::{Nm, Pt, NM_PER_MM};
use serde::{Deserialize, Serialize};

pub mod board_ext;
pub mod board_item;
pub mod classes;
pub mod footprint;
pub mod layer;
pub mod materials;
pub mod net;
pub mod objects;
pub mod output_job;
pub mod page;
pub mod panel;
pub mod project_docs;
pub mod rule_wizard;
pub mod rules;
pub mod sheet_ext;
pub mod sheet_objects;
pub mod stitch_area;
pub mod symbol;
pub mod test_point;
pub use stitch_area::StitchArea;
mod board_shape;
pub mod popts_a;
pub mod popts_b;
pub mod project_options;
pub mod ux;
pub mod variant;
pub mod view_settings;
pub use board_ext::*;
pub use board_item::*;
pub use board_shape::segments_cross;
pub use board_shape::{arc_points, closed_loop_from_pieces};
pub use footprint::*;
pub use layer::*;
pub mod grid_zone;
pub use grid_zone::*;
pub use net::*;
pub use objects::*;
pub use output_job::*;
pub use popts_a::*;
pub use popts_b::*;
pub use project_docs::*;
pub use project_options::*;
pub use rules::*;
pub use sheet_ext::*;
pub use sheet_objects::*;
pub use symbol::*;
pub use ux::*;
pub use variant::*;

// ---------------------------------------------------------------- schematic

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Part {
    /// Stable id, unique in the workspace (0 until `Workspace::assign_uids` gives one).
    #[serde(default)]
    pub uid: u64,
    /// Name of the symbol definition in the sheet's `symbols` (e.g. "Resistor").
    pub symbol: String,
    pub pos: [f32; 2],
    pub rot: u8,
    pub designator: String,
    pub value: String,
    /// Free text shown in Properties; empty means "use the default for this kind".
    #[serde(default)]
    pub description: String,
    /// Library component this part was placed from; empty when it was not placed from the library.
    #[serde(default)]
    pub component: String,
    /// Footprint chosen for this part on the board (the board component's Footprint combo keeps it in step);
    /// empty = the library component's default footprint.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub footprint: String,
    /// The symbol is mirrored left-right on its own frame, before the turn (format 40; older files `mirror`).
    #[serde(default, alias = "mirror", skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub mirror_x: bool,
    /// The symbol is mirrored top-bottom on its own frame, before the turn (format 40).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub mirror_y: bool,
    /// 0 = the single part of a symbol; 1.. = one part of a multi-part symbol. Of the alternative `alt`.
    #[serde(default)]
    pub part: u8,
    /// The alternative of the symbol the part is drawn from (0 = the symbol's own; format 23, see
    /// `SymbolDef::alternates`).
    #[serde(default, skip_serializing_if = "symbol::is_zero_u8")]
    pub alt: u8,
    /// The multi-part component this part belongs to (0 = none). Every part placed together from one multi-part
    /// symbol shares it, and they share the designator too (see `sheet::multipart`). Older files: 0.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub group: u64,
    /// Parameters copied from the library component when the part was placed.
    #[serde(default)]
    pub params: Vec<(String, String)>,
    /// The designator text is not drawn on the sheet (format 8; default: drawn).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub hide_designator: bool,
    /// The comment (value) text is not drawn on the sheet (format 8; default: drawn).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub hide_comment: bool,
    /// A power port's net name is not drawn (a preset with Show Net Name off; default: drawn, no format change).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub hide_net_name: bool,
    /// Names of the parameters drawn on the sheet below the comment (format 8; default: none).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown_params: Vec<String>,
    /// How the part counts in the BOM and Pick&Place (format 9; default: Standard).
    #[serde(default, skip_serializing_if = "PartType::is_standard")]
    pub bom_type: PartType,
    /// Look of the designator text (format 17; None = as before). Its place is the default one moved by
    /// `designator_offset` (sheet units; None = no move).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designator_style: Option<TextStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designator_offset: Option<[f32; 2]>,
    /// Quarter turns of the designator and of the comment column about their anchors (Space turns a selected one;
    /// older files: upright).
    #[serde(default, skip_serializing_if = "symbol::is_zero_u8")]
    pub designator_rot: u8,
    /// Look and offset of the comment, and of the parameters shown under it (format 17; None = as before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_style: Option<TextStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_offset: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "symbol::is_zero_u8")]
    pub comment_rot: u8,
    /// Look and anchor of the net name of a power port (format 17; None = as before). The anchor is the
    /// square of the name's box that sits on the symbol's text point; the name stays upright.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_style: Option<TextStyle>,
    /// Colours of this part's symbol drawing (Properties > Graphical); each unset one is the sheet's colour.
    #[serde(default, skip_serializing_if = "PartColours::is_none")]
    pub colours: PartColours,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
    /// Local changes to pins of this part (Properties > Pins); the symbol is not changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pin_overrides: Vec<crate::model::PinOverride>,
}

/// Per-part colour overrides of a component's drawing on the sheet: the body fill, the body line and the pin
/// colour. None = the sheet's colour (see `SchColors`). Rail (power) symbols keep their own colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartColours {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<[u8; 3]>,
}

impl PartColours {
    pub fn is_none(&self) -> bool {
        *self == PartColours::default()
    }
}

impl Sheet {
    /// The Type of `part` in the current variant: `variant_types` (set by the app from the project's
    /// active variant before drawing or plotting) or else the part's own `bom_type`.
    pub fn bom_type_of(&self, part: &Part) -> PartType {
        self.variant_types.get(&part.designator).copied().unwrap_or(part.bom_type)
    }
}

/// The Type of a component (Properties > General): whether it is built and listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartType {
    /// Listed in the BOM and mounted.
    #[default]
    Standard,
    /// Listed in the BOM (marked DNP) but not mounted: left out of the Pick&Place.
    DoNotPlace,
    /// Not listed in the BOM (still mounted).
    NotInBom,
}

impl PartType {
    pub const ALL: [PartType; 3] = [PartType::Standard, PartType::DoNotPlace, PartType::NotInBom];

    pub fn is_standard(&self) -> bool {
        *self == PartType::Standard
    }

    pub fn label(self) -> &'static str {
        match self {
            PartType::Standard => "Standard",
            PartType::DoNotPlace => "Do Not Place",
            PartType::NotInBom => "Not in BOM",
        }
    }

    /// The type named `s` (case, spaces and underscores ignored), as given to the MCP tool.
    pub fn parse(s: &str) -> Option<PartType> {
        let k: String = s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_lowercase();
        match k.as_str() {
            "standard" => Some(PartType::Standard),
            "donotplace" | "dnp" => Some(PartType::DoNotPlace),
            "notinbom" => Some(PartType::NotInBom),
            _ => None,
        }
    }

    /// A red cross is drawn over the symbol.
    pub fn crossed(self) -> bool {
        self != PartType::Standard
    }
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wire {
    pub points: Vec<[f32; 2]>,
    /// Persistent net number (Net1, Net2, ...; see `netlist::net_numbers`). 0 = not assigned yet.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub net_no: u32,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
    /// Line width (format 38; Small = as before).
    #[serde(default, skip_serializing_if = "crate::model::LineWidth::is_small")]
    pub width: crate::model::LineWidth,
    /// Own colour; None = the document's colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetLabel {
    pub pos: [f32; 2],
    pub text: String,
    /// Anchor, colour, size, font and style (format 17; None = as before). The anchor is the square of the
    /// text box that sits on the label's point (`sheet::text_style::label_point`); `pos` never moves with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<TextStyle>,
    /// Quarter turns of the label, counter-clockwise (format 35; 0 upright, 1 reads upwards, 2 upright on the left
    /// of its point, 3 reads downwards). The connection point `pos` stays where it is. Older files: 0.
    #[serde(default, skip_serializing_if = "symbol::is_zero_u8")]
    pub rot: u8,
    /// Locked: not moved or deleted with the mouse (Properties still edits it).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub locked: bool,
}

/// Schematic sheet. Coordinates are in sheet units: 1 unit = 0.254 mm (10 mil).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Sheet {
    /// Display settings of the schematic editor, saved with the sheet (None = defaults, old saves).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<view_settings::SheetView>,
    pub title: String,
    pub grid: f32,
    pub show_grid: bool,
    pub snap: bool,
    pub paper: String,
    pub show_zones: bool,
    pub zones_h: u32,
    pub zones_v: u32,
    pub origin_upper: bool,
    pub show_border: bool,
    pub sheet_color: [u8; 3],
    pub hotspot_snap: bool,
    /// Page settings this sheet overrides on its project's template (format 22); unset ones follow it.
    #[serde(default, skip_serializing_if = "page::PageOverrides::is_empty")]
    pub page: page::PageOverrides,
    /// How the paper is chosen (Page Options > Formatting and Size), format 23.
    #[serde(default)]
    pub page_mode: PageMode,
    /// The sheet template of this sheet: a `SheetTemplate` document of the project (format 24). None = the
    /// project's template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<u64>,
    /// Width and height in mm of the paper in `PageMode::Custom` (format 24).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_size: Option<[f32; 2]>,
    /// Template scale (`tpl_scale` of the U) the sheet's coordinates were laid out with (format 29; 0 = not
    /// known yet, taken at the next draw). When the U changes, the editor moves everything with the grid
    /// origin so every object keeps its position in U from that origin (`sheet::keep_u_layout`).
    #[serde(default)]
    pub laid_k: f32,
    /// Default font of the texts, from the page settings ("" = default, "Mono"). Set by the app before drawing
    /// or plotting, from the template. Not saved.
    #[serde(skip)]
    pub doc_font: String,
    /// Document parameters (DrawnBy, Author, ...) shown in the title block.
    pub params: std::collections::BTreeMap<String, String>,
    pub parts: Vec<Part>,
    pub wires: Vec<Wire>,
    pub labels: Vec<NetLabel>,
    /// Symbol definitions used by this sheet, by name.
    #[serde(default)]
    pub symbols: std::collections::BTreeMap<String, SymbolDef>,
    // Schematic objects (see `sheet_objects.rs`).
    pub junctions: Vec<Junction>,
    pub no_ercs: Vec<NoErc>,
    /// Parameter Set directives (format 26): net class by attached net.
    #[serde(default)]
    pub param_sets: Vec<ParamSet>,
    /// Differential pair directives (format 26): one per side of a pair.
    #[serde(default)]
    pub diff_marks: Vec<DiffPairMark>,
    pub ports: Vec<Port>,
    pub off_sheets: Vec<OffSheet>,
    pub buses: Vec<Bus>,
    pub bus_entries: Vec<BusEntry>,
    pub sheet_symbols: Vec<SheetSymbol>,
    /// Effective Type of the parts by designator in the project's active variant (app-set before drawing
    /// or plotting; empty = the base Types). Not saved.
    #[serde(skip)]
    pub variant_types: std::collections::BTreeMap<String, PartType>,
    /// Parameters a text may name as `[Name]` (see `project::params`); set by the app before drawing or
    /// plotting, from the sheet's project. Not saved.
    #[serde(skip)]
    pub param_scope: crate::project::params::ParamScope,
    /// The project's net classes, copied in before the sheet is drawn or edited (format 26; the Properties of a
    /// Parameter Set edit them). Not saved.
    #[serde(skip)]
    pub net_classes: Vec<NetClass>,
    /// Set when a net class was edited on this sheet; the app copies `net_classes` back to the project. Not saved.
    #[serde(skip)]
    pub net_classes_edited: bool,
    /// The net and pair of the selected directive (Properties), set by the app from the netlist. Not saved.
    #[serde(skip)]
    pub directive_info: Option<crate::netlist::DirectiveInfo>,
    /// The net, classes and connections of the selected wire, label, port or off-sheet connector (Properties),
    /// set by the app from the netlist. Not saved.
    #[serde(skip)]
    pub object_net: Option<crate::netlist::ObjectNet>,
    pub texts: Vec<SchText>,
    pub notes: Vec<SchNote>,
    pub drawings: Vec<SchDrawing>,
}

pub const SHEET_PARAMS: [&str; 8] = [
    "ApprovedBy",
    "CheckedBy",
    "Author",
    "CompanyName",
    "DrawnBy",
    "Engineer",
    "Organization",
    "Revision",
];

impl Default for Sheet {
    fn default() -> Self {
        Sheet {
            view: None,
            title: "Untitled".into(),
            grid: 10.0,
            show_grid: true,
            snap: true,
            paper: "A4".into(),
            show_zones: true,
            zones_h: 8,
            zones_v: 6,
            origin_upper: true,
            show_border: true,
            sheet_color: [0xff, 0xfc, 0xf0],
            hotspot_snap: true,
            page: Default::default(),
            page_mode: PageMode::Standard,
            template: None,
            laid_k: 0.0,
            custom_size: None,
            doc_font: String::new(),
            params: SHEET_PARAMS.iter().map(|k| (k.to_string(), "*".to_string())).collect(),
            parts: vec![],
            wires: vec![],
            labels: vec![],
            symbols: Default::default(),
            junctions: vec![],
            no_ercs: vec![],
            param_sets: vec![],
            diff_marks: vec![],
            ports: vec![],
            off_sheets: vec![],
            buses: vec![],
            bus_entries: vec![],
            sheet_symbols: vec![],
            variant_types: Default::default(),
            param_scope: Default::default(),
            net_classes: vec![],
            net_classes_edited: false,
            directive_info: None,
            object_net: None,
            texts: vec![],
            notes: vec![],
            drawings: vec![],
        }
    }
}

pub const PAPER_SIZES: [(&str, f32, f32); 5] = [
    ("A4", 297.0, 210.0),
    ("A3", 420.0, 297.0),
    ("A2", 594.0, 420.0),
    ("Letter", 279.4, 215.9),
    ("Tabloid", 431.8, 279.4),
];

pub fn paper_mm(name: &str) -> (f32, f32) {
    PAPER_SIZES.iter().find(|p| p.0 == name).map(|p| (p.1, p.2)).unwrap_or((297.0, 210.0))
}

/// How the paper of a sheet is chosen (format 24). The paper follows the template in `Template` mode, a
/// standard size in `Standard`, and `Sheet::custom_size` in `Custom`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageMode {
    Template,
    #[default]
    Standard,
    Custom,
}

impl Sheet {
    /// The paper of the sheet in mm: its custom size in `PageMode::Custom`, else its standard paper.
    pub fn paper_size_mm(&self) -> (f32, f32) {
        match (self.page_mode, self.custom_size) {
            (PageMode::Custom, Some([w, h])) => (w, h),
            _ => paper_mm(&self.paper),
        }
    }
}

// ---------------------------------------------------------------- schematic units (U)

/// Sheet units (10 mil, the numbers saved in a schematic) per schematic unit U. The grid and the shown
/// coordinates count U: 1 U = 10 sheet units. Saved numbers never change.
pub const SUB_PER_U: f32 = 10.0;
/// Millimetres of one sheet unit as the templates' own geometry is drawn (10 mil).
pub const TPL_SUB_MM: f32 = 0.254;
/// Size of one U in millimetres as a new template has it: 100 mil, the scale every schematic had before.
pub const DEFAULT_UNIT_MM: f32 = 2.54;

/// Factor from template geometry (drawn at `TPL_SUB_MM` per sheet unit) to the sheet units of a schematic
/// whose U is `unit_mm`. 1 at the default; the paper, the frame and the title block keep their size on
/// paper, so they are multiplied by it while the content is not.
pub fn tpl_scale(unit_mm: f32) -> f32 {
    DEFAULT_UNIT_MM / unit_mm.max(1e-3)
}

/// Millimetres of one sheet unit in a schematic whose U is `unit_mm`.
pub fn sub_mm(unit_mm: f32) -> f32 {
    TPL_SUB_MM / tpl_scale(unit_mm)
}

// ---------------------------------------------------------------- board

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Footprint {
    /// Stable id, unique in the workspace (0 until `Workspace::assign_uids` gives one).
    #[serde(default)]
    pub uid: u64,
    /// Name of its `FootprintDef` in the board's `fp_defs` (for built-ins, the names in `FOOTPRINT_NAMES`).
    pub footprint: String,
    pub designator: String,
    pub comment: String,
    pub pos: Pt,
    /// Rotation in degrees, in [0, 360); the same sense as `sheet::rot_deg_v`.
    pub rot_deg: f32,
    pub bottom: bool,
    /// Library component this footprint was placed from; empty when it was not placed from the library.
    #[serde(default)]
    pub component: String,
    /// A locked footprint is not moved by the editor.
    #[serde(default)]
    pub locked: bool,
    /// Net of each pad that has one, by pad number. A pad missing from the list has no net.
    #[serde(default)]
    pub pad_nets: Vec<(String, NetId)>,
    /// uid of the schematic part this footprint is linked to (Component Links); 0 = not linked.
    #[serde(default)]
    pub sch_uid: u64,
    /// Look of the designator (format 17): anchor, colour, size (mm), font and style. None = as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designator_style: Option<TextStyle>,
    /// Where the designator's anchor sits, from the footprint's origin in the footprint's own frame (it
    /// turns with the part). None = above the part, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designator_offset: Option<Pt>,
    /// Turn of the designator text in degrees, in the sense of `rot_deg` (0 = upright, as before). Space turns it a
    /// quarter turn counter-clockwise on the screen; the Properties field types any angle.
    #[serde(default)]
    pub designator_rot: f32,
    /// Designator drawn on the overlay: None = as its definition says (`FootprintDef::show_designator`); the eye
    /// of Properties sets it for this component alone (see `designator_shown`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_designator: Option<bool>,
    /// The comment (the definition's texts with `.Value`) is not drawn on the board (default: drawn).
    #[serde(default, skip_serializing_if = "crate::model::sheet_ext::is_false")]
    pub hide_comment: bool,
    /// Per-pad exceptions to the Plane / Polygon Connect rule, by pad number (format 36).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pad_connect: Vec<(String, PadConnect)>,
    /// Pad classes of each pad, by pad number (`Pcb::object_classes` of kind Pad; format 36).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pad_classes: Vec<(String, Vec<String>)>,
}

impl Footprint {
    /// True when the designator is drawn on the overlay: this component's own setting (the Properties eye), else
    /// its definition's.
    pub fn designator_shown(&self, def: &FootprintDef) -> bool {
        self.show_designator.unwrap_or(def.show_designator)
    }

    /// True when footprint text `text` is drawn: a text holding the comment (`.Value`) is hidden with the comment.
    pub fn text_shown(&self, text: &str) -> bool {
        !(self.hide_comment && text.contains(footprint::VALUE_TOKEN))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub layer: Layer,
    pub width: Nm,
    pub points: Vec<Pt>,
    /// Net the track belongs to; `NetId::NONE` for none.
    #[serde(default)]
    pub net: NetId,
    /// Protected from edits and from the router (format 36).
    #[serde(default, skip_serializing_if = "board_ext::is_false")]
    pub locked: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Via {
    pub pos: Pt,
    pub dia: Nm,
    pub hole: Nm,
    /// Net the via belongs to; `NetId::NONE` for none.
    #[serde(default)]
    pub net: NetId,
    /// Copper span: a through via goes Top-Bottom; blind/buried/micro vias span a drill pair.
    #[serde(default = "via_from_default")]
    pub from: Layer,
    #[serde(default = "via_to_default")]
    pub to: Layer,
    #[serde(default)]
    pub fill: ViaFill,
    /// Solder mask over the via on the top / bottom side.
    #[serde(default)]
    pub tented: [bool; 2],
    #[serde(default)]
    pub backdrill: Option<BackDrill>,
    /// Protected from edits and from the router (format 36).
    #[serde(default, skip_serializing_if = "board_ext::is_false")]
    pub locked: bool,
    /// Via template of the stack-up this via follows (`Stackup::via_templates`, by name); None = Custom (format 36).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Pad sizes per copper layer (format 36; Simple = `dia` everywhere).
    #[serde(default, skip_serializing_if = "ViaStack::is_simple")]
    pub stack: ViaStack,
    /// Plus / minus tolerance of the finished hole (format 36; 0 = none given).
    #[serde(default)]
    pub hole_tol: [Nm; 2],
    /// No pad on inner layers where nothing of the via's net connects (format 36).
    #[serde(default, skip_serializing_if = "board_ext::is_false")]
    pub remove_unused_pads: bool,
    /// How the via joins pours and planes of its net (format 36).
    #[serde(default, skip_serializing_if = "PadConnect::is_rule")]
    pub connect: PadConnect,
    /// Via classes the via belongs to (`Pcb::object_classes` of kind Via; format 36).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    /// Stitching area that made this via (`StitchArea::id`); None for a via placed by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stitch_area: Option<u32>,
}

fn via_from_default() -> Layer {
    Layer::Top
}
fn via_to_default() -> Layer {
    Layer::Bottom
}

impl Default for Via {
    fn default() -> Self {
        Via {
            pos: [Nm::ZERO; 2],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId::NONE,
            from: Layer::Top,
            to: Layer::Bottom,
            fill: ViaFill::None,
            tented: [false; 2],
            backdrill: None,
            locked: false,
            template: None,
            stack: ViaStack::Simple,
            hole_tol: [Nm::ZERO; 2],
            remove_unused_pads: false,
            connect: PadConnect::Rule,
            classes: vec![],
            stitch_area: None,
        }
    }
}

/// Via hole treatment (IPC-4761 style), used by outputs and the 3D view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViaFill {
    #[default]
    None,
    Plugged,
    Filled,
    /// Filled and plated over (needed for via-in-pad).
    FilledCapped,
}

/// Back-drill of a via: from the top or bottom side, removing the stub up to (not including)
/// `keep_layer`, with drill diameter `dia`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackDrill {
    pub from_top: bool,
    pub keep_layer: Layer,
    pub dia: Nm,
}

/// Kind of via from its span in the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViaKind {
    Through,
    /// Reaches one outer layer only.
    Blind,
    /// Inner layers only.
    Buried,
    /// Spans exactly two adjacent copper layers with an outer one (laser microvia).
    Micro,
}

impl Via {
    /// Copper layers the via connects, top to bottom (all copper between `from` and `to`).
    pub fn layers(&self, stack: &Stackup) -> Vec<Layer> {
        let cu = stack.copper_layers();
        let (Some(a), Some(b)) = (cu.iter().position(|l| *l == self.from), cu.iter().position(|l| *l == self.to)) else {
            return cu; // unknown span: treat as through
        };
        let (a, b) = (a.min(b), a.max(b));
        cu[a..=b].to_vec()
    }

    pub fn on_layer(&self, l: Layer, stack: &Stackup) -> bool {
        self.layers(stack).contains(&l)
    }

    pub fn kind(&self, stack: &Stackup) -> ViaKind {
        let cu = stack.copper_layers();
        let ls = self.layers(stack);
        let (first, last) = (ls.first().copied(), ls.last().copied());
        let top = first == cu.first().copied();
        let bottom = last == cu.last().copied();
        match (top, bottom) {
            (true, true) => ViaKind::Through,
            (false, false) => ViaKind::Buried,
            _ if ls.len() == 2
                && stack
                    .drill_pairs
                    .iter()
                    .any(|d| d.laser && ((d.from == self.from && d.to == self.to) || (d.from == self.to && d.to == self.from))) =>
            {
                ViaKind::Micro
            }
            _ => ViaKind::Blind,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PcbText {
    pub layer: Layer,
    pub pos: Pt,
    pub text: String,
    pub height: Nm,
    /// Anchor, colour, font and style (format 17; None = as before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<TextStyle>,
    /// Turn of the string in degrees about its anchor point, in the sense of `Footprint::rot_deg` (format 35; Space
    /// turns it a quarter turn counter-clockwise on the screen). Older files: 0, upright.
    #[serde(default, skip_serializing_if = "crate::model::symbol::is_zero_f32")]
    pub rot_deg: f32,
    /// Protected from edits like a locked track (no format change: older files read false).
    #[serde(default, skip_serializing_if = "board_ext::is_false")]
    pub locked: bool,
}

/// Circuit board. Coordinates are integer nanometres (`Nm`), origin at the board's top-left corner.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Pcb {
    pub board_w: Nm,
    pub board_h: Nm,
    pub corner: Nm,
    pub grid: Nm,
    /// Smallest allowed track width (design rule).
    pub min_width: Nm,
    pub footprints: Vec<Footprint>,
    /// Footprint definitions used on this board, by name; a copy travels with the document.
    #[serde(default)]
    pub fp_defs: std::collections::BTreeMap<String, FootprintDef>,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    pub texts: Vec<PcbText>,
    /// Parameters a board text may name as `[Name]` (see `project::params`); set by the app before drawing
    /// or plotting. Not saved.
    #[serde(skip)]
    pub param_scope: crate::project::params::ParamScope,
    /// Copper and dielectric layers, top to bottom.
    #[serde(default)]
    pub stackup: Stackup,
    /// Non-copper layers offered in the layer bar, after Top and Bottom.
    #[serde(default = "default_shown_layers")]
    pub shown_layers: Vec<Layer>,
    /// Display settings of the board editor, saved with the board (None = defaults, old saves).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<view_settings::PcbView>,
    /// Nets of this board, by id (see `net.rs`).
    #[serde(default)]
    pub nets: Vec<Net>,
    /// Net classes; always contains "Default".
    #[serde(default = "default_net_classes")]
    pub net_classes: Vec<NetClass>,
    /// Board shape as a closed polygon. `None` = the rounded rectangle `board_w` x `board_h` with
    /// `corner` radius (today's shape). When `Some`, `board_w`/`board_h` hold the polygon's extent.
    #[serde(default)]
    pub outline: Option<Vec<Pt>>,
    /// True for a board that has no board shape yet (a new blank board): nothing is drawn as the board, and
    /// the outputs and checks that need a shape say so. `set_outline` clears it (format 32).
    #[serde(default)]
    pub no_board: bool,
    #[serde(default)]
    pub arcs: Vec<BoardArc>,
    #[serde(default)]
    pub fills: Vec<Fill>,
    #[serde(default)]
    pub regions: Vec<Region>,
    #[serde(default)]
    pub lines: Vec<BoardLine>,
    #[serde(default)]
    pub keepouts: Vec<KeepOut>,
    #[serde(default)]
    pub dimensions: Vec<Dimension>,
    #[serde(default)]
    pub rooms: Vec<Room>,
    /// Design rules of this board.
    #[serde(default)]
    pub rules: RuleSet,
    /// Copper pours.
    #[serde(default)]
    pub pours: Vec<Pour>,
    #[serde(default)]
    pub diff_pairs: Vec<DiffPair>,
    #[serde(default)]
    pub length_groups: Vec<LengthGroup>,
    #[serde(default)]
    pub component_classes: Vec<ComponentClass>,
    #[serde(default)]
    pub testpoints: Vec<TestPoint>,
    /// User origin for displayed coordinates (Edit > Origin), board nm.
    #[serde(default)]
    pub origin: Pt,
    /// True once the person set the origin (Edit > Origin > Set). False = the displayed origin is
    /// the board's bottom-left corner (`origin::display_origin`) and `origin` is ignored (format 6).
    #[serde(default)]
    pub origin_set: bool,
    /// Guide lines of the 2D view (format 6).
    #[serde(default)]
    pub guides: Vec<Guide>,
    /// What tracks and tools snap to (format 6).
    #[serde(default)]
    pub snap_to: SnapTargets,
    /// Colour of the grid dots (RGBA; Grid Manager). Default: the dot colour of earlier builds.
    #[serde(default = "default_grid_color")]
    pub grid_color: [u8; 4],
    /// Grid zones of the Grid Manager (priority = list order; format unchanged, empty in older saves).
    #[serde(default)]
    pub grid_zones: Vec<GridZone>,
    /// Split areas of negative plane layers (see `StackLayer::plane`).
    #[serde(default)]
    pub plane_splits: Vec<PlaneSplit>,
    /// Signal paths through series components: length matching follows these.
    #[serde(default)]
    pub xsignals: Vec<XSignal>,
    /// Project stack-up document this board follows (`DocKind::Stackup`, by document id); None =
    /// the board's own `stackup` only (boards before format 4).
    #[serde(default)]
    pub stackup_doc: Option<u64>,
    /// Project rules document this board follows (`DocKind::Rules`); None = the board's own `rules`.
    #[serde(default)]
    pub rules_doc: Option<u64>,
    /// Copies of board documents placed on this panel; empty for a plain board.
    #[serde(default)]
    pub board_arrays: Vec<panel::BoardArray>,
    /// Rails, breakaways, fiducials and tooling holes of this panel.
    #[serde(default)]
    pub panel: panel::Panel,
    /// Temperature rise in degrees C that the track current limits (IPC-2221) are worked out for
    /// (Board Properties > Track Current; format 26).
    #[serde(default = "default_track_temp_rise")]
    pub track_temp_rise: f32,
    /// Mechanical (non-plated) holes (format 28).
    #[serde(default)]
    pub holes: Vec<BoardHole>,
    /// Board notes: shown in the editor and the Notes tab of Messages, never plotted (format 28).
    #[serde(default)]
    pub notes: Vec<BoardNote>,
    /// Graphic shapes (circle, ellipse, rectangles, polygon, Bezier...) on a chosen layer (format 28).
    #[serde(default)]
    pub graphics: Vec<BoardGraphic>,
    /// Polygon Pour Cutouts: areas every pour leaves empty, per layer (format 28).
    #[serde(default)]
    pub pour_cutouts: Vec<PourCutout>,
    /// Via, pad and layer classes (format 36). Net and component classes have their own lists.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub object_classes: Vec<ObjectClass>,
    /// How new copper pours are named (format 39). Default "Pour N".
    #[serde(default, skip_serializing_if = "is_default_naming")]
    pub polygon_naming: PolygonNaming,
    /// Which designator placed components show (format 39). Default Physical.
    #[serde(default, skip_serializing_if = "is_default_designator")]
    pub designator_display: DesignatorDisplay,
    /// Stitching areas and their parameters; their vias name them (`Via::stitch_area`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stitch_areas: Vec<StitchArea>,
}

fn is_default_naming(n: &PolygonNaming) -> bool {
    *n == PolygonNaming::default()
}

fn is_default_designator(d: &DesignatorDisplay) -> bool {
    *d == DesignatorDisplay::default()
}

/// Default temperature rise of the track current limits: 20 degrees C.
pub fn default_track_temp_rise() -> f32 {
    20.0
}

impl Pcb {
    /// The layers listed in the layer bar: Top, the Mid-Layers of the stackup, Bottom, then `shown_layers`.
    pub fn bar_layers(&self) -> Vec<Layer> {
        let mids = self.stackup.copper_layers().into_iter().filter(|l| matches!(l, Layer::Mid(_)));
        let mut out = vec![Layer::Top];
        out.extend(mids);
        out.push(Layer::Bottom);
        out.extend(self.shown_layers.iter().copied());
        out
    }
}

/// Default grid dot colour (grey, as the grid was drawn before it had a colour).
pub fn default_grid_color() -> [u8; 4] {
    [0x5a, 0x5a, 0x5a, 0xff]
}

impl Default for Pcb {
    fn default() -> Self {
        Pcb {
            view: None,
            object_classes: vec![],
            polygon_naming: PolygonNaming::default(),
            designator_display: DesignatorDisplay::default(),
            board_w: Nm::from_mm(80.0),
            board_h: Nm::from_mm(60.0),
            corner: Nm::from_mm(3.0),
            grid: Nm::from_mm(0.25),
            min_width: Nm::from_mm(0.2),
            footprints: vec![],
            fp_defs: Default::default(),
            tracks: vec![],
            vias: vec![],
            texts: vec![],
            param_scope: Default::default(),
            stackup: Stackup::default(),
            shown_layers: default_shown_layers(),
            nets: vec![],
            net_classes: default_net_classes(),
            outline: None,
            no_board: false,
            arcs: vec![],
            fills: vec![],
            regions: vec![],
            lines: vec![],
            keepouts: vec![],
            dimensions: vec![],
            rooms: vec![],
            rules: RuleSet::default(),
            pours: vec![],
            diff_pairs: vec![],
            length_groups: vec![],
            component_classes: vec![],
            testpoints: vec![],
            origin: [Nm::ZERO; 2],
            origin_set: false,
            guides: vec![],
            snap_to: SnapTargets::default(),
            grid_color: default_grid_color(),
            grid_zones: Vec::new(),
            plane_splits: vec![],
            stackup_doc: None,
            rules_doc: None,
            board_arrays: vec![],
            panel: Default::default(),
            xsignals: vec![],
            track_temp_rise: default_track_temp_rise(),
            holes: vec![],
            notes: vec![],
            graphics: vec![],
            pour_cutouts: vec![],
            stitch_areas: vec![],
        }
    }
}

// ---------------------------------------------------------------- workspace

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum DocKind {
    Sheet(Box<Sheet>),
    Pcb(Box<Pcb>),
    Bom,
    Script(String),
    /// Project stack-up (layers, materials, drill pairs, impedance profiles); boards linked to it
    /// (`Pcb::stackup_doc`) take their stack from here.
    Stackup(Box<Stackup>),
    /// Project design rules; boards linked to it (`Pcb::rules_doc`) use these rules.
    Rules(Box<RuleSet>),
    /// The project's own component library.
    Library(Box<ProjectLibrary>),
    /// Variants editor of the project (the data stays in `Project::variant_defs`).
    Variants,
    /// An output job.
    OutJob(Box<OutputJob>),
    /// Draftsman-style drawing.
    Drawing(Box<Drawing>),
    /// Assembly: the board plus other 3D items (board view 1).
    Assembly(Box<Assembly>),
    /// Sheet template (paper + title block) of the project's schematics (format 6).
    SheetTemplate(Box<SheetTemplate>),
    /// A view of a library of this computer. Only in the hidden Library Items project, which
    /// is never saved: the library's own files hold the data.
    LibDoc(Box<LibDocRef>),
}

/// Which list of a library a `DocKind::LibDoc` shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LibView {
    Components,
    Symbols,
    Footprints,
    /// The component templates (`part_types`) of the library, in its `Templates.json`.
    Templates,
}

impl LibView {
    /// The three views, in the order of the General tree.
    pub const ALL: [LibView; 4] = [LibView::Components, LibView::Symbols, LibView::Footprints, LibView::Templates];

    /// The name shown in the tree and in the document title.
    pub fn label(self) -> &'static str {
        match self {
            LibView::Components => "Components",
            LibView::Symbols => "Symbols",
            LibView::Footprints => "Footprints",
            LibView::Templates => "Templates",
        }
    }

    /// The key used in tree keys and screenshot arguments ("components", "symbols", "footprints").
    pub fn key(self) -> &'static str {
        match self {
            LibView::Components => "components",
            LibView::Symbols => "symbols",
            LibView::Footprints => "footprints",
            LibView::Templates => "templates",
        }
    }

    /// The view with this key (`key()`), ignoring case.
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_key(key: &str) -> Option<LibView> {
        LibView::ALL.into_iter().find(|v| v.key().eq_ignore_ascii_case(key.trim()))
    }
}

/// The library and the view a `DocKind::LibDoc` document shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibDocRef {
    /// The library's folder name (empty for a project library).
    pub library: String,
    pub view: LibView,
    /// Set for the views of a project library: the id of the project's library document (`DocKind::Library`), whose
    /// contents the views edit (the project's copies; the general library files are never touched).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_lib: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Document {
    pub id: u64,
    pub name: String,
    pub kind: DocKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub variants: Vec<String>,
    #[serde(default)]
    pub current_variant: usize,
    pub docs: Vec<Document>,
    /// Variant contents, by name.
    #[serde(default)]
    pub variant_defs: Vec<Variant>,
    /// Outputs of the project.
    #[serde(default)]
    pub output_job: OutputJob,
    /// The project's ERC matrix and check levels. `None` = the built-in standard settings
    /// (`ErcSettings::standard`); see `Project::erc_settings` in `netlist/erc.rs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub erc_matrix: Option<crate::netlist::erc::ErcSettings>,
    /// Where documents taken from a general library came from: document id → library item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<(u64, LibraryOrigin)>,
    /// Version Major.Minor shown in the project tree (format 6).
    #[serde(default)]
    pub version: ProjectVersion,
    /// The `DocKind::SheetTemplate` document every sheet of the project draws its title block from;
    /// None = the built-in block (format 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_template: Option<u64>,
    /// Folder the project was created in (New project); "" = the workspace folder.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// Project Options tabs.
    #[serde(default)]
    pub options: ProjectOptions,
    /// Net classes of the project (format 26), shared by every schematic and board of the project. Parameter
    /// Set directives name them; Update PCB copies the ones in use to the board. Empty = only "Default".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net_classes: Vec<NetClass>,
    /// The last schematic net number handed out (Net1, Net2, ...); see `netlist::net_numbers` (format-neutral: 0 = none yet).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub next_net_no: u32,
}

impl Workspace {
    /// Gives every part and footprint that has no uid (0) a fresh one from `next_id`, walking
    /// projects, documents, then parts and footprints in order. Existing uids are kept; `next_id`
    /// is moved past the largest uid in use so new ids never collide.
    pub fn assign_uids(&mut self) {
        let mut max = 0;
        for project in &self.projects {
            for doc in &project.docs {
                if let DocKind::Sheet(s) = &doc.kind {
                    max = s.parts.iter().map(|p| p.uid).fold(max, u64::max);
                }
                if let DocKind::Pcb(p) = &doc.kind {
                    max = p.footprints.iter().map(|f| f.uid).fold(max, u64::max);
                }
            }
        }
        let mut next = self.next_id.max(max + 1);
        let mut take = |uid: &mut u64| {
            if *uid == 0 {
                *uid = next;
                next += 1;
            }
        };
        for project in &mut self.projects {
            for doc in &mut project.docs {
                match &mut doc.kind {
                    DocKind::Sheet(s) => s.parts.iter_mut().for_each(|p| take(&mut p.uid)),
                    DocKind::Pcb(p) => p.footprints.iter_mut().for_each(|f| take(&mut f.uid)),
                    _ => {}
                }
            }
        }
        self.next_id = next;
    }
}

impl Project {
    pub fn new(name: String) -> Self {
        Project {
            name,
            next_net_no: 0,
            variants: vec!["[No Variations]".into()],
            current_variant: 0,
            docs: vec![],
            variant_defs: vec![],
            output_job: OutputJob::default(),
            erc_matrix: None,
            origins: vec![],
            version: ProjectVersion::default(),
            sheet_template: None,
            folder: String::new(),
            options: Default::default(),
            net_classes: vec![],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    pub projects: Vec<Project>,
    pub next_id: u64,
    /// File format version: 0 = mm floats (before Nm), 1 = integer nanometres, 2 = symbols as data.
    #[serde(default)]
    pub format: u32,
}

/// Format written by this version. Older files are migrated on open (`workspace_from_json`).
pub const WORKSPACE_FORMAT: u32 = 40;

/// A mirror axis of a selection: `X` flips left-right (x changes sign), `Y` flips top-bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MirrorAxis {
    X,
    Y,
}

/// Reads a saved workspace of any format and returns it in the current one.
pub fn workspace_from_json(s: &str) -> Result<Workspace, String> {
    let mut v: serde_json::Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
    let format = v.get("format").and_then(|f| f.as_u64()).unwrap_or(0);
    if format > WORKSPACE_FORMAT as u64 {
        return Err(format!(
            "This file was saved by a newer PCBCraft (format {format}); this version reads format {WORKSPACE_FORMAT}."
        ));
    }
    if format == 0 {
        migrate_v0_v1(&mut v);
    }
    if format <= 1 {
        migrate_v1_v2(&mut v);
    }
    if format <= 2 {
        migrate_v2_v3(&mut v);
    }
    if format <= 3 {
        migrate_v3_v4(&mut v);
    }
    if format <= 4 {
        migrate_v4_v5(&mut v);
    }
    if format <= 5 {
        migrate_v5_v6(&mut v);
    }
    if format <= 6 {
        migrate_v6_v7(&mut v);
    }
    if format <= 7 {
        migrate_v7_v8(&mut v);
    }
    if format <= 8 {
        migrate_v8_v9(&mut v);
    }
    if format <= 9 {
        migrate_v9_v10(&mut v);
    }
    if format <= 10 {
        migrate_v10_v11(&mut v);
    }
    if format <= 11 {
        migrate_v11_v12(&mut v);
    }
    if format <= 12 {
        migrate_v12_v13(&mut v);
    }
    if format <= 13 {
        migrate_v13_v14(&mut v);
    }
    if format <= 14 {
        migrate_v14_v15(&mut v);
    }
    if format <= 15 {
        migrate_v15_v16(&mut v);
    }
    if format <= 16 {
        migrate_v16_v17(&mut v);
    }
    if format <= 17 {
        migrate_v17_v18(&mut v);
    }
    if format <= 18 {
        migrate_v18_v19(&mut v);
    }
    if format <= 19 {
        migrate_v19_v20(&mut v);
    }
    if format < 21 {
        migrate_v20_v21(&mut v);
    }
    if format < 22 {
        migrate_v21_v22(&mut v);
    }
    if format < 23 {
        migrate_v22_v23(&mut v);
    }
    if format < 24 {
        migrate_v23_v24(&mut v);
    }
    if format < 25 {
        migrate_v24_v25(&mut v);
    }
    if format < 26 {
        migrate_v25_v26(&mut v);
    }
    if format < 27 {
        migrate_v26_v27(&mut v);
    }
    if format < 28 {
        migrate_v27_v28(&mut v);
    }
    if format < 29 {
        migrate_v28_v29(&mut v);
    }
    if format < 30 {
        migrate_v29_v30(&mut v);
    }
    if format < 31 {
        migrate_v30_v31(&mut v);
    }
    if format < 32 {
        migrate_v31_v32(&mut v);
    }
    if format < 33 {
        migrate_v32_v33(&mut v);
    }
    if format <= 33 {
        migrate_v33_v34(&mut v);
    }
    if format <= 34 {
        migrate_v34_v35(&mut v);
    }
    if format <= 35 {
        migrate_v35_v36(&mut v);
    }
    if format <= 36 {
        migrate_v36_v37(&mut v);
    }
    if format <= 37 {
        migrate_v37_v38(&mut v);
    }
    if format <= 38 {
        migrate_v38_v39(&mut v);
    }
    if format <= 39 {
        migrate_v39_v40(&mut v);
    }
    migrate_footprint_rot(&mut v);
    if let Some(obj) = v.as_object_mut() {
        obj.insert("format".into(), WORKSPACE_FORMAT.into());
    }
    let mut ws = serde_json::from_value::<Workspace>(v).map_err(|e| e.to_string())?;
    for project in &mut ws.projects {
        // Definitions missing from the documents come from the project library first.
        crate::project::projlib_ops::fill_missing_defs(project);
        for doc in &mut project.docs {
            match &mut doc.kind {
                DocKind::Sheet(s) => s.ensure_defs(),
                DocKind::Pcb(pcb) => pcb.ensure_defs(),
                _ => {}
            }
        }
    }
    ws.assign_uids();
    Ok(ws)
}

/// Format 1 named the fixed kind of parts and footprints; format 2 names their symbol and footprint
/// definitions (`kind` becomes `symbol` / `footprint`).
/// Format 3 (2026-11-12) adds HDI vias (span, fill, tenting, back-drill), drill pairs, plane layers and
/// splits, impedance profiles, pad stacks / custom pads / slots / paste expansion, net-ties and 3D model
/// references. Every new field has a serde default that means "as before" (through vias, no planes...),
/// so nothing needs rewriting.
fn migrate_v2_v3(_v: &mut serde_json::Value) {}

/// Format 4 adds project documents (stack-up, rules, library, variants, output
/// jobs, drawings, assemblies) and the board links `stackup_doc` / `rules_doc`. Old projects keep
/// their boards' own stack-up and rules (links None), so nothing needs rewriting.
fn migrate_v3_v4(_v: &mut serde_json::Value) {}

/// Format 5 adds xSignals on boards, impedance profiles applied to net classes
/// (`applies_to`), panels and snippets in the general library. All new fields default to
/// "none", so nothing needs rewriting.
fn migrate_v4_v5(_v: &mut serde_json::Value) {}

/// Format 6 shows board coordinates from the bottom-left corner, y up. An
/// origin the person had set (not (0, 0)) is kept (`origin_set`); the old default (0, 0) becomes
/// "not set" (bottom-left). Also adds guides, snap targets, project version and sheet templates
/// (defaults = as before).
fn migrate_v5_v6(v: &mut serde_json::Value) {
    let Some(projects) = v.get_mut("projects").and_then(|p| p.as_array_mut()) else {
        return;
    };
    for project in projects {
        let Some(docs) = project.get_mut("docs").and_then(|d| d.as_array_mut()) else {
            continue;
        };
        for doc in docs {
            if let Some(pcb) = doc.get_mut("kind").and_then(|k| k.get_mut("Pcb")) {
                migrate_pcb_v5_v6(pcb);
            }
        }
    }
}

/// Format 7 adds the Project Options tabs (`Project::options`); the defaults
/// mean "as before", so nothing needs rewriting.
fn migrate_v6_v7(_v: &mut serde_json::Value) {}

/// v7 -> v8: `Part` gained `hide_designator`, `hide_comment` and `shown_params`; their defaults
/// (designator and comment drawn, no parameter drawn) apply to old files, so nothing to convert.
fn migrate_v7_v8(_v: &mut serde_json::Value) {}

/// v8 -> v9: `Part` gained `bom_type` (Standard, Do Not Place, Not in BOM); the default, Standard,
/// applies to old files, so nothing to convert.
fn migrate_v8_v9(_v: &mut serde_json::Value) {}

/// v9 -> v10: `VariantItem` gained `kind` (the Type of a component in one variant). Old items have none:
/// they keep the old meaning (not fitted = Do Not Place, see `VariantItem::part_type`), so nothing to convert.
fn migrate_v9_v10(_v: &mut serde_json::Value) {}

/// v10 -> v11: sheet templates gain a frame style, a margin, the block's
/// anchor corner, line widths, text alignment and arcs, circles, curves and rectangles. Every new field
/// has a serde default that means "as before" (bottom-right block, the frame from `show_zones`), so
/// nothing needs rewriting.
fn migrate_v10_v11(_v: &mut serde_json::Value) {}

/// Format 12 adds `OutputJob.zip_sections` (no zip). The field has a serde default, so nothing is rewritten.
fn migrate_v11_v12(_v: &mut serde_json::Value) {}

/// Format 13 adds `OutputItem.settings` (the options of each output: units, format, layers, columns, sides...).
/// Every field has a serde default that means "as before", so nothing needs rewriting.
fn migrate_v12_v13(_v: &mut serde_json::Value) {}

/// Format 14: `TbText` gains `valign` (serde default top, so older texts read as before). Nothing to change.
fn migrate_v13_v14(_v: &mut serde_json::Value) {}

/// Format 15: sheet templates keep their block's `anchor` as two fields, `sheet_corner` (where the block sits
/// on the sheet) and `origin` (the block corner the element coordinates count from). A template saved with
/// only `anchor` reads with `sheet_corner` = `anchor` and no `origin`, which means the same corner
/// (`SheetTemplate::origin`), so nothing needs rewriting.
fn migrate_v14_v15(_v: &mut serde_json::Value) {}

/// Format 16 (2026-11-14) adds the standard project parameters (`ProjectParameters::standard`: Title,
/// ApprovedBy, Author, ...). The field has a serde default (every name reads as empty), so old projects
/// read as before and nothing needs rewriting.
fn migrate_v15_v16(_v: &mut serde_json::Value) {}

/// v16 -> v17: texts on schematics and boards get an optional `TextStyle` (anchor, colour, size, font,
/// style), part designators and comments get their own style and offset (`Part::designator_style` ...),
/// and net labels, ports and notes get an optional style. Off-sheet connectors get an optional style too
/// (`OffSheet::style`), and power ports the look of their net name (`Part::name_style`). In every case the
/// anchor point (`pos`, the connection point) stays where it is and only the drawing turns around it.
/// Every new field is optional with "as before" as the default, so nothing is rewritten.
/// Junctions get an `auto` flag (`Junction::auto`, serde default false): every dot in an older file is
/// one the person placed.
fn migrate_v16_v17(_v: &mut serde_json::Value) {}

/// Format 18 adds `SheetTemplate::unit_mm` ("1 U ="). The field has a serde default of 2.54 mm,
/// which is the scale every schematic had, so no saved number is rewritten: sheet coordinates stay in
/// sheet units (10 per U).
fn migrate_v17_v18(_v: &mut serde_json::Value) {}

/// Format 19 (2026-11-15) changes the pad shapes to Rect, Round, Slot and Custom, with a corner radius on
/// every pad. The board copies of the footprint definitions (`Pcb::fp_defs`) are rewritten here: a rounded
/// rectangle becomes a Rect with its radius, an oval a Slot (`footprint::migrate_pad_shapes`).
fn migrate_v18_v19(v: &mut serde_json::Value) {
    footprint::migrate_pad_shapes(v);
}

/// Format 20 adds the offsets of the parts of a multi-part symbol (`SymbolDef::part_offsets`, the single-part view
/// and the All canvas). A symbol without offsets gets the automatic layout, so nothing needs rewriting.
fn migrate_v19_v20(_v: &mut serde_json::Value) {}

/// Format 21 adds the hand-drawn single-part drawing of a multi-part symbol (`SymbolDef::single`). A symbol without
/// one is laid out from its parts, as before, so nothing needs rewriting.
fn migrate_v20_v21(_v: &mut serde_json::Value) {}

/// Format 22 adds the page settings: a sheet's overrides of its template (`Sheet::page`, absent = none) and the
/// template's snap distance and font (`SheetTemplate::snap_distance` / `font`, serde defaults = as before:
/// 4 sheet units, the hotspot reach of earlier builds, and the default font). Nothing needs rewriting.
fn migrate_v21_v22(_v: &mut serde_json::Value) {}

/// Format 23 replaces a symbol's single drawing by alternatives (`SymbolDef::alternates`). The single drawing reads as
/// the alternative "Single" (`SymbolDef::from`, which runs for every symbol read), and it is alternative 1. A placed
/// part that used the single drawing (part 0 of such a symbol) becomes part 1 of alternative 1, which draws the same
/// objects; the other placed parts keep their alternative 0 and part, as before.
fn migrate_v22_v23(v: &mut serde_json::Value) {
    let Some(projects) = v.get_mut("projects").and_then(|p| p.as_array_mut()) else {
        return;
    };
    for project in projects {
        let Some(docs) = project.get_mut("docs").and_then(|d| d.as_array_mut()) else {
            continue;
        };
        for doc in docs {
            let Some(sheet) = doc.get_mut("kind").and_then(|k| k.get_mut("Sheet")) else {
                continue;
            };
            migrate_sheet_single(sheet);
        }
    }
}

/// The part of `migrate_v22_v23` for one sheet: its symbols with a single drawing, and their parts that use it.
fn migrate_sheet_single(sheet: &mut serde_json::Value) {
    let singles: Vec<String> = sheet
        .get("symbols")
        .and_then(|s| s.as_object())
        .map(|m| {
            m.iter()
                .filter(|(_, d)| d.get("single").is_some_and(|x| !x.is_null()))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    if singles.is_empty() {
        return;
    }
    let Some(parts) = sheet.get_mut("parts").and_then(|p| p.as_array_mut()) else {
        return;
    };
    for part in parts {
        let on_single = part.get("symbol").and_then(|s| s.as_str()).is_some_and(|s| singles.iter().any(|x| x == s));
        if on_single && part.get("part").and_then(|p| p.as_u64()).unwrap_or(0) == 0 {
            part["part"] = 1.into();
            part["alt"] = 1.into();
        }
    }
}

/// Format 24 adds the per-sheet page settings: `Sheet::page_mode` (default Standard, as the Page Options showed
/// before), `Sheet::template` (absent = the project's template), `Sheet::custom_size` (absent = none), and the
/// sheet border colour (`SheetTemplate::border_color` and `PageOverrides::border_color`, absent = black). Every
/// new field has a serde default that means "as before", so nothing needs rewriting.
fn migrate_v23_v24(_v: &mut serde_json::Value) {}

/// Format 25 adds the schematic drawings circle, elliptical arc, round rectangle, Bezier curve and picture
/// (`SchDrawing`). Their fields all have serde defaults and the kinds are new variants, so an older save has
/// nothing to rewrite.
fn migrate_v24_v25(_v: &mut serde_json::Value) {}

/// Format 26 adds the board's track temperature rise (`Pcb::track_temp_rise`, 20 degrees C by default).
/// The field has a serde default, so an older save reads unchanged with the default.
fn migrate_v25_v26(_v: &mut serde_json::Value) {}

/// Format 27 adds the schematic directives Parameter Set (`Sheet::param_sets`), Differential Pair marks
/// (`Sheet::diff_marks`) and the project's net classes (`Project::net_classes`). All have serde defaults
/// (empty lists), so an older save has nothing to rewrite.
fn migrate_v26_v27(_v: &mut serde_json::Value) {}

/// Format 28 adds the board's mechanical holes (`Pcb::holes`), notes (`Pcb::notes`), graphic shapes
/// (`Pcb::graphics`) and pour cutouts (`Pcb::pour_cutouts`). All are empty lists by default, so an older
/// save has nothing to rewrite.
fn migrate_v27_v28(_v: &mut serde_json::Value) {}

/// Format 29 adds the template scale a sheet was laid out with (`Sheet::laid_k`). It defaults to 0 (not
/// known), which the editor replaces with the current scale at the next draw, so nothing is rewritten.
fn migrate_v28_v29(_v: &mut serde_json::Value) {}

/// Format 30 (2026-11-18) gives each project library its component templates (`ProjectLibrary::part_types`), copies
/// of the general library's templates. A library document without the list reads as none, so nothing needs rewriting.
/// It also adds the schematic net numbers (`Wire::net_no`, `Project::next_net_no`, Net1, Net2...): absent = 0, and
/// `netlist::net_numbers::assign_all` numbers the wires on load.
fn migrate_v29_v30(_v: &mut serde_json::Value) {}

/// Format 31 (2026-11-18): a footprint's courtyard was drawn on Mechanical 15 before format 7. The library moved it to
/// Top Courtyard (`library::migrate_v6_v7`), but a board kept its own copy of each definition (`Pcb::fp_defs`) on
/// Mechanical 15, so the board's courtyard was lost to DRC, placement and 3D. Board definitions move the same way.
fn migrate_v30_v31(v: &mut serde_json::Value) {
    let pcbs = v
        .get_mut("projects")
        .and_then(|p| p.as_array_mut())
        .into_iter()
        .flatten()
        .filter_map(|p| p.get_mut("docs")?.as_array_mut())
        .flatten()
        .filter_map(|d| d.get_mut("kind")?.get_mut("Pcb"));
    for pcb in pcbs {
        migrate_pcb_v30_v31(pcb);
    }
}

/// Format 32: Mechanical 1 and 2 were the fabrication pair (F.Fab / B.Fab) inside footprints and the board
/// shape and panel routes on the board. Footprint graphics and texts on them move to Top / Bottom Assembly;
/// the board's own objects stay (Mechanical 1 is the Board Shape), panel routes go to Route Tool Path.
fn migrate_v31_v32(v: &mut serde_json::Value) {
    let pcbs = v
        .get_mut("projects")
        .and_then(|p| p.as_array_mut())
        .into_iter()
        .flatten()
        .filter_map(|p| p.get_mut("docs")?.as_array_mut())
        .flatten()
        .filter_map(|d| d.get_mut("kind")?.get_mut("Pcb"));
    for pcb in pcbs {
        migrate_pcb_v31_v32(pcb);
    }
}

/// `migrate_v31_v32` for one board; also used for per-document files (`project::files`).
pub fn migrate_pcb_v31_v32(pcb: &mut serde_json::Value) {
    if let Some(defs) = pcb.get_mut("fp_defs").and_then(|d| d.as_object_mut()) {
        for def in defs.values_mut() {
            fab_layers_to_assembly(def);
        }
    }
    // A panel (a board with copies on it): its Mechanical 1 lines are the routes of the panel.
    let is_panel = pcb.get("board_arrays").and_then(|a| a.as_array()).is_some_and(|a| !a.is_empty());
    if is_panel {
        let mech1 = serde_json::json!({ "Mechanical": 1 });
        for line in pcb.get_mut("lines").and_then(|l| l.as_array_mut()).into_iter().flatten() {
            if let Some(layer) = line.get_mut("layer").filter(|l| **l == mech1) {
                *layer = "RouteToolPath".into();
            }
        }
    }
    // Boards saved before format 32 do not list the new layers in their layer bar.
    if let Some(shown) = pcb.get_mut("shown_layers").and_then(|s| s.as_array_mut()) {
        for name in ["AssemblyTop", "AssemblyBottom", "RouteToolPath"] {
            if !shown.iter().any(|l| l.as_str() == Some(name)) {
                shown.push(name.into());
            }
        }
    }
}

/// Format 33: a room was on a copper layer (Top or Bottom Layer). Rooms now sit on the Rooms layer and keep only
/// their side (`Room::bottom`). Each board's rooms move over (`migrate_pcb_v32_v33`).
/// Format 34 adds the board picture (`BoardShapeKind::Image`, a new kind of board graphic) and the schematic
/// picture's border (a field with a default). Older saves have neither, so nothing moves.
fn migrate_v33_v34(_v: &mut serde_json::Value) {}

/// Format 35 turns texts that could not turn: a board string has `rot_deg` and a net label `rot`. Both default to
/// upright, which is how older files drew them, so nothing moves (the per-document files need no step either).
fn migrate_v34_v35(_v: &mut serde_json::Value) {}

/// Format 36 adds settings with defaults that match how older files behaved: locked
/// tracks, vias, fills and holes; via templates, via stacks, hole tolerance, unused-pad removal and connection
/// style; hole shapes, plating, net and fabrication; pour fill modes and pad connection; per-pad connection and
/// classes; dimension units; more classes per net and via/pad/layer classes. Older vias carry no template: they
/// show as Custom until one is picked. Nothing moves.
fn migrate_v35_v36(_v: &mut serde_json::Value) {}

/// Format 37 adds circular guides (`Guide::circle`). Older guides are lines and carry no circle field, so nothing moves.
fn migrate_v36_v37(_v: &mut serde_json::Value) {}

/// Format 38 adds `locked` to the schematic
/// objects, widths and colours of wires and buses, junction size and colour, selective No ERC, collapsed notes and
/// note colours, line style / fill colour / transparency of graphics (`DrawExt`), and per-pin overrides of parts.
/// Every new field defaults to how older files looked, so nothing changes.
fn migrate_v37_v38(_v: &mut serde_json::Value) {}

/// Format 39 adds `Pcb.polygon_naming` and
/// `Pcb.designator_display`. Their defaults (Pour N, Physical) are how older files behaved, so nothing moves.
fn migrate_v38_v39(_v: &mut serde_json::Value) {}

/// Format 40 (mirror X and Y of schematic parts, `Part::mirror_x` and `mirror_y`): the old `mirror` flag of a part
/// becomes `mirror_x` (it was never drawn before, so the parts look as they did).
fn migrate_v39_v40(v: &mut serde_json::Value) {
    let sheets = v
        .get_mut("projects")
        .and_then(|p| p.as_array_mut())
        .into_iter()
        .flatten()
        .filter_map(|p| p.get_mut("docs")?.as_array_mut())
        .flatten()
        .filter_map(|d| d.get_mut("kind")?.get_mut("Sheet"));
    for sheet in sheets {
        migrate_sheet_v39_v40(sheet);
    }
}

/// `migrate_v39_v40` for one schematic sheet: each part's `mirror` moves to `mirror_x`.
pub fn migrate_sheet_v39_v40(sheet: &mut serde_json::Value) {
    for part in sheet.get_mut("parts").and_then(|p| p.as_array_mut()).into_iter().flatten() {
        let Some(obj) = part.as_object_mut() else { continue };
        if let Some(m) = obj.remove("mirror") {
            obj.insert("mirror_x".into(), m);
        }
    }
}

fn migrate_v32_v33(v: &mut serde_json::Value) {
    let pcbs = v
        .get_mut("projects")
        .and_then(|p| p.as_array_mut())
        .into_iter()
        .flatten()
        .filter_map(|p| p.get_mut("docs")?.as_array_mut())
        .flatten()
        .filter_map(|d| d.get_mut("kind")?.get_mut("Pcb"));
    for pcb in pcbs {
        migrate_pcb_v32_v33(pcb);
    }
}

/// `migrate_v32_v33` for one board: each room's layer becomes its side (`bottom` for Bottom Layer, else top), and
/// the Rooms layer is listed in the layer bar. Also used for per-document files (`project::files`).
pub fn migrate_pcb_v32_v33(pcb: &mut serde_json::Value) {
    for room in pcb.get_mut("rooms").and_then(|r| r.as_array_mut()).into_iter().flatten() {
        let Some(obj) = room.as_object_mut() else { continue };
        let bottom = obj.remove("layer").is_some_and(|l| l.as_str() == Some("Bottom"));
        obj.insert("bottom".into(), bottom.into());
    }
    if let Some(shown) = pcb.get_mut("shown_layers").and_then(|s| s.as_array_mut()) {
        if !shown.iter().any(|l| l.as_str() == Some("Rooms")) {
            shown.push("Rooms".into());
        }
    }
}

/// Moves the graphics and texts of a footprint (JSON) on Mechanical 1 to Top Assembly and on Mechanical 2 to
/// Bottom Assembly (the F.Fab / B.Fab pair, format 32). Used for footprints of boards and of libraries.
pub fn fab_layers_to_assembly(fp: &mut serde_json::Value) {
    retarget_footprint_layer(fp, &serde_json::json!({ "Mechanical": 1 }), "AssemblyTop");
    retarget_footprint_layer(fp, &serde_json::json!({ "Mechanical": 2 }), "AssemblyBottom");
}

/// `migrate_v30_v31` for one board (its `fp_defs`); also used for per-document files (`project::files`).
pub fn migrate_pcb_v30_v31(pcb: &mut serde_json::Value) {
    if let Some(defs) = pcb.get_mut("fp_defs").and_then(|d| d.as_object_mut()) {
        for def in defs.values_mut() {
            courtyard_mech15_to_top(def);
        }
    }
}

/// Moves every graphic and text of a footprint (JSON) drawn on Mechanical 15 to Top Courtyard (format 7).
pub fn courtyard_mech15_to_top(fp: &mut serde_json::Value) {
    retarget_footprint_layer(fp, &serde_json::json!({ "Mechanical": 15 }), "CourtyardTop");
}

/// Sets the layer of every footprint graphic and text whose layer is `old` (JSON) to the layer named `new`.
fn retarget_footprint_layer(fp: &mut serde_json::Value, old: &serde_json::Value, new: &str) {
    for key in ["graphics", "texts"] {
        let Some(items) = fp.get_mut(key).and_then(|g| g.as_array_mut()) else {
            continue;
        };
        for item in items {
            // A graphic is an externally tagged enum ({"Line": {...}}); a text is the object itself.
            let bodies: Vec<&mut serde_json::Value> = match item.as_object_mut() {
                Some(o) if key == "graphics" => o.values_mut().collect(),
                _ => vec![item],
            };
            for body in bodies {
                let Some(o) = body.as_object_mut() else { continue };
                if o.get("layer") == Some(old) {
                    o.insert("layer".into(), new.into());
                }
            }
        }
    }
}

/// The board part of `migrate_v5_v6`; also used for per-document files (`project::files`).
pub fn migrate_pcb_v5_v6(pcb: &mut serde_json::Value) {
    let set = pcb
        .get("origin")
        .and_then(|o| o.as_array())
        .is_some_and(|a| a.iter().any(|c| c.as_i64().unwrap_or(0) != 0));
    if let Some(obj) = pcb.as_object_mut() {
        obj.insert("origin_set".into(), set.into());
    }
}

fn migrate_v1_v2(v: &mut serde_json::Value) {
    let Some(projects) = v.get_mut("projects").and_then(|p| p.as_array_mut()) else {
        return;
    };
    for project in projects {
        let Some(docs) = project.get_mut("docs").and_then(|d| d.as_array_mut()) else {
            continue;
        };
        for doc in docs {
            if let Some(sheet) = doc.get_mut("kind").and_then(|k| k.get_mut("Sheet")) {
                symbol::migrate_sheet_v1_v2(sheet);
            }
            if let Some(pcb) = doc.get_mut("kind").and_then(|k| k.get_mut("Pcb")) {
                footprint::migrate_pcb_v1_v2(pcb);
                migrate_mechanical_layer_names(pcb);
            }
        }
    }
}

/// Footprints saved with a quarter-turn count (`"rot": n`: format 1, and dev builds of format 2)
/// keep the turn as degrees (`"rot_deg": n * 90`). Files that already have `rot_deg` are left alone.
fn migrate_footprint_rot(v: &mut serde_json::Value) {
    let fps = v
        .get_mut("projects")
        .and_then(|p| p.as_array_mut())
        .into_iter()
        .flatten()
        .filter_map(|p| p.get_mut("docs")?.as_array_mut())
        .flatten()
        .filter_map(|d| d.get_mut("kind")?.get_mut("Pcb")?.get_mut("footprints")?.as_array_mut())
        .flatten();
    for fp in fps.filter_map(|f| f.as_object_mut()) {
        if let Some(turns) = fp.remove("rot") {
            fp.entry("rot_deg").or_insert_with(|| (turns.as_f64().unwrap_or(0.0) * 90.0).into());
        }
    }
}

/// Format 1 and 2 named the only mechanical layer `"Mechanical1"`; it is now `{"Mechanical": 1}`.
/// Applies to the layer of tracks and texts, and to the graphics of footprint definitions.
fn migrate_mechanical_layer_names(pcb: &mut serde_json::Value) {
    fn rename(v: &mut serde_json::Value) {
        if v.as_str() == Some("Mechanical1") {
            *v = serde_json::json!({"Mechanical": 1});
        }
    }
    // Tracks and texts are flat objects with a `layer` field.
    for key in ["tracks", "texts"] {
        for item in pcb.get_mut(key).and_then(|l| l.as_array_mut()).into_iter().flatten() {
            if let Some(layer) = item.get_mut("layer") {
                rename(layer);
            }
        }
    }
    // Footprint graphics are enum values such as {"Line": {"layer": ..}}.
    let Some(defs) = pcb.get_mut("fp_defs").and_then(|d| d.as_object_mut()) else {
        return;
    };
    for def in defs.values_mut() {
        for graphic in def.get_mut("graphics").and_then(|g| g.as_array_mut()).into_iter().flatten() {
            for body in graphic.as_object_mut().into_iter().flat_map(|o| o.values_mut()) {
                if let Some(layer) = body.get_mut("layer") {
                    rename(layer);
                }
            }
        }
    }
}

/// Format 0 stored board lengths as f32 millimetres; format 1 stores integer nanometres.
fn migrate_v0_v1(v: &mut serde_json::Value) {
    fn to_nm(x: &mut serde_json::Value) {
        if let Some(mm) = x.as_f64() {
            *x = ((mm * NM_PER_MM).round() as i64).into();
        }
    }
    fn scalar(o: &mut serde_json::Value, key: &str) {
        if let Some(x) = o.get_mut(key) {
            to_nm(x);
        }
    }
    fn point(o: &mut serde_json::Value, key: &str) {
        if let Some(arr) = o.get_mut(key).and_then(|x| x.as_array_mut()) {
            arr.iter_mut().for_each(to_nm);
        }
    }
    let Some(projects) = v.get_mut("projects").and_then(|p| p.as_array_mut()) else {
        return;
    };
    for project in projects {
        let Some(docs) = project.get_mut("docs").and_then(|d| d.as_array_mut()) else {
            continue;
        };
        for doc in docs {
            let Some(pcb) = doc.get_mut("kind").and_then(|k| k.get_mut("Pcb")) else {
                continue;
            };
            for key in ["board_w", "board_h", "corner", "grid", "min_width"] {
                scalar(pcb, key);
            }
            if let Some(fps) = pcb.get_mut("footprints").and_then(|f| f.as_array_mut()) {
                for fp in fps {
                    point(fp, "pos");
                }
            }
            if let Some(tracks) = pcb.get_mut("tracks").and_then(|t| t.as_array_mut()) {
                for t in tracks {
                    scalar(t, "width");
                    if let Some(pts) = t.get_mut("points").and_then(|p| p.as_array_mut()) {
                        pts.iter_mut().for_each(|p| {
                            if let Some(xy) = p.as_array_mut() {
                                xy.iter_mut().for_each(to_nm);
                            }
                        });
                    }
                }
            }
            if let Some(vias) = pcb.get_mut("vias").and_then(|t| t.as_array_mut()) {
                for via in vias {
                    point(via, "pos");
                    scalar(via, "dia");
                    scalar(via, "hole");
                }
            }
            if let Some(texts) = pcb.get_mut("texts").and_then(|t| t.as_array_mut()) {
                for text in texts {
                    point(text, "pos");
                    scalar(text, "height");
                }
            }
        }
    }
}

pub const SCRIPT_TEMPLATE: &str = "{ New script }\n\nProcedure Main;\nBegin\n    ShowMessage('Hello');\nEnd;\n";

#[cfg(any(test, feature = "test-support"))]
fn part(symbol: &str, x: f32, y: f32, rot: u8, des: &str, val: &str) -> Part {
    Part {
        uid: 0,
        symbol: symbol.into(),
        pos: [x, y],
        rot,
        designator: des.into(),
        value: val.into(),
        description: String::new(),
        component: String::new(),
        mirror_x: false,
        mirror_y: false,
        part: 0,
        params: vec![],
        ..Default::default()
    }
}

#[cfg(any(test, feature = "test-support"))]
fn wire(pts: &[(f32, f32)]) -> Wire {
    Wire {
        color: None,
        locked: false,
        width: Default::default(),
        net_no: 0,
        points: pts.iter().map(|&(x, y)| [x, y]).collect(),
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn demo_sheet() -> Sheet {
    let mut sheet = Sheet {
        title: "DemoBoard".into(),
        parts: vec![
            part("Power Port", 200.0, 200.0, 0, "", "VCC"),
            part("Resistor", 200.0, 250.0, 1, "R1", "10k"),
            part("Capacitor", 200.0, 340.0, 1, "C1", "100n"),
            part("Ground Port", 200.0, 400.0, 0, "", "GND"),
            part("Integrated Circuit", 400.0, 300.0, 0, "U1", "TIMER"),
            part("Power Port", 330.0, 240.0, 0, "", "VCC"),
            part("Ground Port", 300.0, 370.0, 0, "", "GND"),
            part("Sheet Port", 520.0, 270.0, 0, "", "OUT"),
            part("Resistor", 600.0, 400.0, 0, "R2", "470"),
            part("Diode", 680.0, 400.0, 0, "D1", "LED"),
            part("Ground Port", 740.0, 440.0, 0, "", "GND"),
            part("Capacitor", 560.0, 560.0, 1, "C2", "10u"),
            part("Power Port", 560.0, 520.0, 0, "", "VCC"),
            part("Ground Port", 560.0, 600.0, 0, "", "GND"),
        ],
        wires: vec![
            wire(&[(200.0, 200.0), (200.0, 230.0)]),
            wire(&[(200.0, 270.0), (200.0, 320.0)]),
            wire(&[(200.0, 360.0), (200.0, 400.0)]),
            wire(&[(200.0, 290.0), (360.0, 290.0)]),
            wire(&[(360.0, 270.0), (330.0, 270.0), (330.0, 240.0)]),
            wire(&[(360.0, 330.0), (300.0, 330.0), (300.0, 370.0)]),
            wire(&[(440.0, 270.0), (520.0, 270.0)]),
            wire(&[(520.0, 400.0), (580.0, 400.0)]),
            wire(&[(620.0, 400.0), (660.0, 400.0)]),
            wire(&[(700.0, 400.0), (740.0, 400.0), (740.0, 440.0)]),
            wire(&[(560.0, 520.0), (560.0, 540.0)]),
            wire(&[(560.0, 580.0), (560.0, 600.0)]),
        ],
        labels: vec![
            NetLabel {
                locked: false,
                rot: 0,
                pos: [460.0, 270.0],
                text: "OUT".into(),
                style: None,
            },
            NetLabel {
                locked: false,
                rot: 0,
                pos: [530.0, 400.0],
                text: "OUT".into(),
                style: None,
            },
        ],
        ..Sheet::default()
    };
    sheet.ensure_defs();
    sheet
}

#[cfg(any(test, feature = "test-support"))]
fn fp(footprint: &str, des: &str, comment: &str, x: f64, y: f64, rot: u8) -> Footprint {
    Footprint {
        pad_connect: vec![],
        pad_classes: vec![],
        uid: 0,
        footprint: footprint.into(),
        designator: des.into(),
        comment: comment.into(),
        pos: [Nm::from_mm(x), Nm::from_mm(y)],
        rot_deg: rot as f32 * 90.0,
        bottom: false,
        component: String::new(),
        locked: false,
        pad_nets: vec![],
        sch_uid: 0,
        designator_style: None,
        designator_offset: None,
        designator_rot: 0.0,
        show_designator: None,
        hide_comment: false,
    }
}

#[cfg(any(test, feature = "test-support"))]
fn track(layer: Layer, pts: &[(f64, f64)]) -> Track {
    Track {
        locked: false,
        layer,
        width: Nm::from_mm(0.3),
        points: pts.iter().map(|&(x, y)| [Nm::from_mm(x), Nm::from_mm(y)]).collect(),
        net: NetId::NONE,
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn demo_pcb() -> Pcb {
    use Layer::*;
    let mut pcb = Pcb {
        board_w: Nm::from_mm(80.0),
        board_h: Nm::from_mm(64.0),
        corner: Nm::from_mm(4.0),
        grid: Nm::from_mm(0.25),
        min_width: Nm::from_mm(0.2),
        footprints: vec![
            fp("KEY-SWITCH", "SW1", "Key", 14.0, 14.0, 0),
            fp("KEY-SWITCH", "SW2", "Key", 66.0, 14.0, 0),
            fp("KEY-SWITCH", "SW3", "Key", 14.0, 50.0, 0),
            fp("KEY-SWITCH", "SW4", "Key", 66.0, 50.0, 0),
            fp("DIP-8", "U1", "TIMER", 40.0, 24.0, 0),
            fp("HDR-1x4", "J1", "Header 4", 40.0, 48.0, 1),
            fp("RES-0603", "R1", "10k", 24.0, 30.0, 0),
            fp("RES-0603", "R2", "470", 56.0, 30.0, 0),
            fp("CAP-0603", "C1", "100n", 34.0, 36.0, 1),
            fp("CAP-0603", "C2", "10u", 46.0, 36.0, 1),
            fp("LED-0805", "D1", "LED", 40.0, 8.0, 0),
            fp("HOLE-3.2", "H1", "Hole", 4.5, 32.0, 0),
            fp("HOLE-3.2", "H2", "Hole", 75.5, 32.0, 0),
        ],
        fp_defs: Default::default(),
        tracks: vec![
            track(Top, &[(16.54, 8.92), (30.0, 8.92), (36.19, 15.11), (36.19, 20.19)]),
            track(Top, &[(62.19, 11.46), (52.0, 11.46), (43.81, 19.65), (43.81, 20.19)]),
            track(Top, &[(24.8, 30.0), (31.46, 30.0), (36.19, 25.27)]),
            track(Top, &[(55.2, 30.0), (48.54, 30.0), (43.81, 25.27)]),
            track(Top, &[(34.0, 35.2), (34.0, 30.0), (36.19, 27.81)]),
            track(Top, &[(46.0, 35.2), (46.0, 30.0), (43.81, 27.81)]),
            track(Top, &[(41.0, 8.0), (46.0, 8.0)]),
            track(Bottom, &[(16.54, 44.92), (23.2, 38.26), (23.2, 30.0)]),
            track(Bottom, &[(62.19, 47.46), (56.8, 42.07), (56.8, 30.0)]),
            track(Bottom, &[(36.19, 48.0), (36.19, 39.0), (34.0, 36.8)]),
            track(Bottom, &[(43.81, 48.0), (43.81, 39.0), (46.0, 36.8)]),
            track(Bottom, &[(46.0, 8.0), (67.62, 8.0), (68.54, 8.92)]),
            track(Bottom, &[(10.19, 47.46), (10.19, 56.0), (30.73, 56.0), (38.73, 48.0)]),
            track(Bottom, &[(68.54, 44.92), (68.54, 56.0), (49.27, 56.0), (41.27, 48.0)]),
        ],
        vias: vec![Via {
            pos: [Nm::from_mm(46.0), Nm::from_mm(8.0)],
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: NetId::NONE,
            ..Default::default()
        }],
        texts: vec![PcbText {
            locked: false,
            rot_deg: 0.0,
            layer: TopOverlay,
            pos: [Nm::from_mm(40.0), Nm::from_mm(60.0)],
            text: "DemoBoard v1.0".into(),
            height: Nm::from_mm(3.0),
            style: None,
        }],
        stackup: Stackup::default(),
        shown_layers: default_shown_layers(),
        ..Pcb::default()
    };
    pcb.ensure_defs();
    pcb
}

#[cfg(any(test, feature = "test-support"))]
/// The demo board with three nets (GND, VCC, OUT) assigned by hand. The drawing is the same as
/// `demo_pcb`'s; the nets only show in the Properties panel, the PCB panel and MCP. Used by `demo_workspace`.
pub fn demo_pcb_with_nets() -> Pcb {
    let mut pcb = demo_pcb();
    let gnd = pcb.add_net("GND", NetClass::DEFAULT);
    let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
    let out = pcb.add_net("OUT", NetClass::DEFAULT);
    for i in [0, 1] {
        pcb.tracks[i].net = vcc;
    }
    for i in [12, 13] {
        pcb.tracks[i].net = gnd;
    }
    for i in [6, 11] {
        pcb.tracks[i].net = out;
    }
    pcb.vias[0].net = out;
    // footprints: 6 = R1, 7 = R2, 8 = C1, 10 = D1
    pcb.set_pad_net(6, "1", vcc);
    pcb.set_pad_net(7, "2", out);
    pcb.set_pad_net(8, "2", gnd);
    pcb.set_pad_net(10, "2", out);
    // Every copper object touching a netted object gets its net, so the demo is consistent
    // (no "other net" pads at the ends of netted tracks).
    let conn = crate::board::connectivity::analyze(&pcb);
    for c in &conn.clusters {
        let [net] = c.nets[..] else { continue };
        for item in &c.items {
            match *item {
                BoardItem::Pad { fp, pad } => {
                    let num = pcb.def_of(&pcb.footprints[fp]).and_then(|d| d.pads.get(pad)).map(|p| p.number.clone());
                    if let Some(num) = num {
                        pcb.set_pad_net(fp, &num, net);
                    }
                }
                BoardItem::TrackSeg { track, .. } => pcb.tracks[track].net = net,
                BoardItem::Via(i) => pcb.vias[i].net = net,
                _ => {}
            }
        }
    }
    pcb
}

#[cfg(any(test, feature = "test-support"))]
pub const DEMO_SCRIPT: &str = "{ Script1.pas\n  Sample script: shows a few lines in the Messages panel.\n  Use Tools > Run Script (F9) to try it. }\n\nProcedure Main;\nVar\n    Count : Integer;\nBegin\n    Count := 3;\n    ShowMessage('Hello from Script1');\n    ShowMessage('This workspace has a sample board');\n    If Count > 2 Then\n        ShowMessage('Script finished');\nEnd;\n";

#[cfg(any(test, feature = "test-support"))]
pub fn demo_workspace() -> Workspace {
    let sensor = Project {
        next_net_no: 0,
        name: "Sensor_V2.PrjPcb".into(),
        variants: vec!["[No Variations]".into()],
        current_variant: 0,
        docs: vec![
            Document {
                id: 10,
                name: "Sensor_V2.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(Sheet {
                    title: "Sensor_V2".into(),
                    ..Sheet::default()
                })),
            },
            Document {
                id: 11,
                name: "Sensor_V2.PcbDoc".into(),
                kind: DocKind::Pcb(Box::default()),
            },
        ],
        variant_defs: vec![],
        output_job: OutputJob::default(),
        erc_matrix: None,
        origins: vec![],
        version: ProjectVersion::default(),
        sheet_template: None,
        folder: String::new(),
        options: Default::default(),
        net_classes: vec![],
    };
    let demo = Project {
        next_net_no: 0,
        name: "DemoBoard.PrjPcb".into(),
        variants: vec!["[No Variations]".into(), "Prod".into()],
        current_variant: 0,
        docs: vec![
            Document {
                id: 1,
                name: "DemoBoard.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(demo_sheet())),
            },
            Document {
                id: 2,
                name: "DemoBoard.PcbDoc".into(),
                kind: DocKind::Pcb(Box::new(demo_pcb_with_nets())),
            },
            Document {
                id: 3,
                name: "BOM.BomDoc".into(),
                kind: DocKind::Bom,
            },
            Document {
                id: 4,
                name: "Script1.pas".into(),
                kind: DocKind::Script(DEMO_SCRIPT.into()),
            },
        ],
        variant_defs: vec![],
        output_job: OutputJob::default(),
        erc_matrix: None,
        origins: vec![],
        version: ProjectVersion::default(),
        sheet_template: None,
        folder: String::new(),
        options: Default::default(),
        net_classes: vec![],
    };
    let mut ws = Workspace {
        name: "Project Group 1.DsnWrk".into(),
        projects: vec![sensor, demo],
        next_id: 20,
        format: WORKSPACE_FORMAT,
    };
    ws.assign_uids();
    ws
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footprint_text_visibility_is_saved_only_when_set_and_old_files_show_both() {
        let mut pcb = demo_pcb_with_nets();
        let plain = serde_json::to_string(&pcb.footprints[0]).unwrap();
        assert!(
            !plain.contains("show_designator") && !plain.contains("hide_comment"),
            "nothing written by default"
        );
        let f = &mut pcb.footprints[0];
        f.show_designator = Some(false);
        f.hide_comment = true;
        let back: Footprint = serde_json::from_str(&serde_json::to_string(f).unwrap()).unwrap();
        assert_eq!((back.show_designator, back.hide_comment), (Some(false), true));
        let old: Footprint = serde_json::from_str(&plain).unwrap();
        assert_eq!(
            (old.show_designator, old.hide_comment),
            (None, false),
            "an old file: as its definition, comment drawn"
        );
        let def = FootprintDef {
            show_designator: false,
            ..Default::default()
        };
        assert!(!old.designator_shown(&def) && back.text_shown("no value here") && !back.text_shown("[.Value]"));
    }

    fn as_value(ws: &Workspace) -> serde_json::Value {
        serde_json::to_value(ws).unwrap()
    }

    /// The demo workspace as the old saves have it: the demo board with every net removed (old saves
    /// have none). Removing nets keeps the uids, so the result compares equal to the migrated saves.
    fn demo_workspace_without_nets() -> Workspace {
        let mut ws = demo_workspace();
        for doc in ws.projects.iter_mut().flat_map(|p| p.docs.iter_mut()) {
            // the old saves call the BOM document "DemoBoard.BomDoc"
            if matches!(doc.kind, DocKind::Bom) {
                doc.name = "DemoBoard.BomDoc".into();
            }
            if let (DocKind::Pcb(pcb), "DemoBoard.PcbDoc") = (&mut doc.kind, doc.name.as_str()) {
                for id in pcb.nets.iter().map(|n| n.id).collect::<Vec<_>>() {
                    pcb.remove_net(id);
                }
            }
        }
        ws
    }

    /// A format 38 save opens in format 39 with the default polygon naming and designator display, and a
    /// board that sets them keeps them through a save.
    #[test]
    fn a_format_38_save_opens_with_the_default_board_options() {
        let mut ws = demo_workspace();
        for doc in ws.projects.iter_mut().flat_map(|p| p.docs.iter_mut()) {
            if let DocKind::Pcb(pcb) = &mut doc.kind {
                pcb.polygon_naming = PolygonNaming::NetN;
                pcb.designator_display = DesignatorDisplay::Logical;
            }
        }
        let mut v = as_value(&ws);
        v["format"] = serde_json::json!(38);
        let mut found_default = false;
        for p in v["projects"].as_array_mut().unwrap() {
            for d in p["docs"].as_array_mut().unwrap() {
                if let Some(pcb) = d["kind"].get_mut("Pcb") {
                    pcb.as_object_mut().unwrap().remove("polygon_naming");
                    pcb.as_object_mut().unwrap().remove("designator_display");
                    found_default = true;
                }
            }
        }
        assert!(found_default, "the demo workspace has a board");
        let back = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(back.format, WORKSPACE_FORMAT);
        for doc in back.projects.iter().flat_map(|p| p.docs.iter()) {
            if let DocKind::Pcb(pcb) = &doc.kind {
                assert_eq!(pcb.polygon_naming, PolygonNaming::PourN);
                assert_eq!(pcb.designator_display, DesignatorDisplay::Physical);
            }
        }
        // a board that sets them saves them and reads them back
        let mut ws2 = demo_workspace();
        for doc in ws2.projects.iter_mut().flat_map(|p| p.docs.iter_mut()) {
            if let DocKind::Pcb(pcb) = &mut doc.kind {
                pcb.polygon_naming = PolygonNaming::LayerN;
                pcb.designator_display = DesignatorDisplay::Logical;
            }
        }
        let back2 = workspace_from_json(&serde_json::to_string(&ws2).unwrap()).unwrap();
        for doc in back2.projects.iter().flat_map(|p| p.docs.iter()) {
            if let DocKind::Pcb(pcb) = &doc.kind {
                assert_eq!(pcb.polygon_naming, PolygonNaming::LayerN);
                assert_eq!(pcb.designator_display, DesignatorDisplay::Logical);
            }
        }
    }

    /// A format 22 save reads unchanged in format 23: the new sheet fields take their defaults and nothing
    /// else moves. The page settings the save has (overrides, a template's frame) come through as they were.
    #[test]
    fn a_format_22_save_reads_unchanged_in_format_23() {
        let mut ws = demo_workspace();
        if let DocKind::Sheet(s) = &mut ws.projects[1].docs[0].kind {
            s.page.snap_distance = Some(2.0);
        }
        let mut v = as_value(&ws);
        v["format"] = serde_json::json!(22);
        let old = serde_json::to_string(&v).unwrap();
        let back = workspace_from_json(&old).expect("a format 22 save reads");
        assert_eq!(back.format, WORKSPACE_FORMAT);
        let mut want = as_value(&ws);
        want["format"] = serde_json::json!(WORKSPACE_FORMAT);
        assert_eq!(as_value(&back), want);
        let DocKind::Sheet(s) = &back.projects[1].docs[0].kind else {
            panic!("the sheet")
        };
        assert_eq!(s.page_mode, PageMode::Standard, "a sheet from before the page modes is in Standard");
        assert_eq!(s.template, None);
        assert_eq!(s.custom_size, None);
        assert_eq!(s.page.snap_distance, Some(2.0));
    }

    /// A format 33 save reads in format 34 unchanged: no board picture, no schematic border, nothing moves.
    #[test]
    fn a_format_33_save_reads_unchanged_in_format_34() {
        let ws = demo_workspace();
        let mut v = as_value(&ws);
        v["format"] = serde_json::json!(33);
        let old = serde_json::to_string(&v).unwrap();
        let back = workspace_from_json(&old).expect("a format 33 save reads");
        assert_eq!(back.format, WORKSPACE_FORMAT);
        let mut want = as_value(&ws);
        want["format"] = serde_json::json!(WORKSPACE_FORMAT);
        assert_eq!(as_value(&back), want);
    }

    /// A format 34 save reads in format 35 unchanged: its board strings and net labels are upright (`rot_deg` 0,
    /// `rot` 0) and nothing else moves. A turned string and a turned label keep their turn through a save and a load.
    #[test]
    fn format_35_turns_strings_and_net_labels_and_a_format_34_save_reads_upright() {
        let ws = demo_workspace();
        let mut v = as_value(&ws);
        v["format"] = serde_json::json!(34);
        let old = serde_json::to_string(&v).unwrap();
        assert!(
            !old.contains("\"rot_deg\":0.0,\"layer\"") && !old.contains("rot_deg\":30"),
            "upright texts write no turn"
        );
        let back = workspace_from_json(&old).expect("a format 34 save reads");
        assert_eq!(back.format, WORKSPACE_FORMAT);
        let mut want = as_value(&ws);
        want["format"] = serde_json::json!(WORKSPACE_FORMAT);
        assert_eq!(as_value(&back), want);
        // Turned objects round-trip.
        let mut ws = demo_workspace();
        let mut have = (false, false);
        for d in ws.projects.iter_mut().flat_map(|p| p.docs.iter_mut()) {
            match &mut d.kind {
                DocKind::Pcb(pcb) => {
                    pcb.texts.push(PcbText {
                        locked: false,
                        rot_deg: 30.0,
                        layer: Layer::TopOverlay,
                        pos: [Nm::from_mm(5.0); 2],
                        text: "R".into(),
                        height: Nm::from_mm(1.0),
                        style: None,
                    });
                    have.0 = true;
                }
                DocKind::Sheet(s) => {
                    s.labels.push(NetLabel {
                        locked: false,
                        rot: 1,
                        pos: [10.0, 20.0],
                        text: "UP".into(),
                        style: None,
                    });
                    have.1 = true;
                }
                _ => {}
            }
        }
        assert!(have.0 && have.1, "the demo has a board and a sheet");
        let json = serde_json::to_string(&ws).unwrap();
        let back = workspace_from_json(&json).expect("reads");
        let mut found = (false, false);
        for d in back.projects.iter().flat_map(|p| p.docs.iter()) {
            match &d.kind {
                DocKind::Pcb(pcb) => found.0 |= pcb.texts.iter().any(|t| t.text == "R" && t.rot_deg == 30.0),
                DocKind::Sheet(s) => found.1 |= s.labels.iter().any(|l| l.text == "UP" && l.rot == 1 && l.pos == [10.0, 20.0]),
                _ => {}
            }
        }
        assert_eq!(found, (true, true), "the turns survive a save and a load");
        // An old string and label (no field) read upright.
        let t: PcbText = serde_json::from_str(r#"{"layer":"TopOverlay","pos":[0,0],"text":"A","height":1000000}"#).expect("an old string");
        assert_eq!(t.rot_deg, 0.0);
        let l: NetLabel = serde_json::from_str(r#"{"pos":[1.0,2.0],"text":"A"}"#).expect("an old label");
        assert_eq!(l.rot, 0);
    }

    /// A board picture keeps its bytes (base64 in the JSON) through a save and a load, and its box, turns and
    /// border with it.
    #[test]
    fn a_board_picture_round_trips_its_bytes() {
        let img = image::RgbaImage::from_fn(48, 24, |x, y| image::Rgba([(x * 5) as u8, 90, (y * 9) as u8, 255]));
        let mut cur = std::io::Cursor::new(vec![]);
        img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
        let png = cur.into_inner();
        let mut ws = demo_workspace();
        let pcb = ws.projects.iter_mut().flat_map(|p| p.docs.iter_mut()).find_map(|d| match &mut d.kind {
            DocKind::Pcb(p) => Some(p),
            _ => None,
        });
        let pcb = pcb.expect("the demo has a board");
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: Nm::from_mm(0.2),
            shape: BoardShapeKind::Image {
                min: [Nm::from_mm(5.0), Nm::from_mm(5.0)],
                max: [Nm::from_mm(15.0), Nm::from_mm(10.0)],
                rot: 3,
                keep_aspect: true,
                px: [48, 24],
                name: "logo.png".into(),
                data: base64_encode(&png),
                border: true,
            },
        });
        let text = serde_json::to_string(&ws).unwrap();
        let back = workspace_from_json(&text).expect("the save reads");
        let pcb = back.projects.iter().flat_map(|p| p.docs.iter()).find_map(|d| match &d.kind {
            DocKind::Pcb(p) => p.graphics.last().cloned(),
            _ => None,
        });
        let g = pcb.expect("the picture is there");
        let BoardShapeKind::Image {
            data, rot, border, name, px, ..
        } = &g.shape
        else {
            panic!("a picture")
        };
        assert_eq!(base64_decode(data), Some(png));
        assert_eq!((*rot, *border, name.as_str(), *px), (3, true, "logo.png", [48, 24]));
    }

    #[test]
    fn v0_save_migrates_to_the_demo_workspace() {
        let migrated = workspace_from_json(include_str!("../../tests/fixtures/workspace_v0.json")).unwrap();
        assert_eq!(migrated.format, WORKSPACE_FORMAT);
        assert_eq!(as_value(&migrated), as_value(&demo_workspace_without_nets()));
    }

    #[test]
    fn v1_save_migrates_to_the_demo_workspace() {
        let migrated = workspace_from_json(include_str!("../../tests/fixtures/workspace_v1.json")).unwrap();
        assert_eq!(migrated.format, WORKSPACE_FORMAT);
        assert_eq!(as_value(&migrated), as_value(&demo_workspace_without_nets()));
    }

    #[test]
    fn a_format_30_board_courtyard_on_mechanical_15_moves_to_top_courtyard() {
        let mut ws = demo_workspace();
        let court = FpGraphic::Rect {
            layer: Layer::Mechanical(15),
            a: [Nm::from_mm(-2.0), Nm::from_mm(-1.0)],
            b: [Nm::from_mm(2.0), Nm::from_mm(1.0)],
            width: Nm::from_mm(0.1),
            r: Nm::ZERO,
        };
        let mut found = false;
        for p in ws.projects.iter_mut() {
            for d in p.docs.iter_mut() {
                if let DocKind::Pcb(pcb) = &mut d.kind {
                    let def = pcb.fp_defs.entry("T".into()).or_insert_with(|| FootprintDef {
                        name: "T".into(),
                        ..Default::default()
                    });
                    def.graphics.push(court.clone());
                    found = true;
                }
            }
        }
        assert!(found, "the demo has a board");
        let mut v = as_value(&ws);
        v["format"] = 30.into();
        let back = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(back.format, WORKSPACE_FORMAT);
        let layers: Vec<Layer> = back
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .filter_map(|d| match &d.kind {
                DocKind::Pcb(pcb) => Some(
                    pcb.fp_defs
                        .values()
                        .flat_map(|def| def.graphics.iter().map(|g| g.layer()).collect::<Vec<_>>())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(layers.contains(&Layer::CourtyardTop), "{layers:?}");
        assert!(!layers.contains(&Layer::Mechanical(15)), "{layers:?}");
        // The per-document reader moves the same graphics (a document saved at format 30).
        let graphic = serde_json::to_value(&court).unwrap();
        let mut pcb = serde_json::json!({ "fp_defs": { "T": { "graphics": [graphic] } } });
        migrate_pcb_v30_v31(&mut pcb);
        assert_eq!(pcb["fp_defs"]["T"]["graphics"][0]["Rect"]["layer"], serde_json::json!("CourtyardTop"));
    }

    #[test]
    fn a_format_31_board_moves_footprint_fab_layers_to_assembly_and_keeps_its_board_shape() {
        let mut ws = demo_workspace();
        let line = |layer: Layer| FpGraphic::Line {
            layer,
            a: [Nm::ZERO; 2],
            b: [Nm::from_mm(1.0), Nm::ZERO],
            width: Nm::from_mm(0.1),
        };
        let mut found = false;
        for p in ws.projects.iter_mut() {
            for d in p.docs.iter_mut() {
                if let DocKind::Pcb(pcb) = &mut d.kind {
                    let def = pcb.fp_defs.entry("F".into()).or_insert_with(|| FootprintDef {
                        name: "F".into(),
                        ..Default::default()
                    });
                    def.graphics.push(line(Layer::Mechanical(1)));
                    def.graphics.push(line(Layer::Mechanical(2)));
                    pcb.lines.push(BoardLine {
                        locked: false,
                        layer: Layer::Mechanical(1),
                        a: [Nm::ZERO; 2],
                        b: [Nm::from_mm(5.0), Nm::ZERO],
                        width: Nm::from_mm(0.1),
                    });
                    found = true;
                }
            }
        }
        assert!(found, "the demo has a board");
        let mut v = as_value(&ws);
        v["format"] = 31.into();
        let back = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(back.format, WORKSPACE_FORMAT);
        let mut fab = vec![];
        let mut board_lines = vec![];
        for p in &back.projects {
            for d in &p.docs {
                if let DocKind::Pcb(pcb) = &d.kind {
                    fab.extend(pcb.fp_defs["F"].graphics.iter().map(|g| g.layer()));
                    board_lines.extend(pcb.lines.iter().map(|l| l.layer));
                }
            }
        }
        assert_eq!(&fab[..2], &[Layer::AssemblyTop, Layer::AssemblyBottom], "{fab:?}");
        assert!(board_lines.contains(&Layer::Mechanical(1)), "the board shape stays: {board_lines:?}");
        assert!(
            back.projects.iter().flat_map(|p| p.docs.iter()).all(|d| match &d.kind {
                DocKind::Pcb(pcb) => pcb.shown_layers.contains(&Layer::AssemblyTop) && pcb.shown_layers.contains(&Layer::RouteToolPath),
                _ => true,
            }),
            "old boards show the new layers in the layer bar"
        );
    }

    #[test]
    fn a_panel_route_on_mechanical_1_becomes_route_tool_path() {
        let mech1 = serde_json::json!({ "Mechanical": 1 });
        let mut panel = serde_json::json!({
            "board_arrays": [{ "doc": 3 }],
            "lines": [{ "layer": mech1, "a": [0, 0], "b": [1, 0], "width": 1 }, { "layer": { "Mechanical": 2 }, "a": [0, 0], "b": [1, 0], "width": 1 }]
        });
        migrate_pcb_v31_v32(&mut panel);
        assert_eq!(panel["lines"][0]["layer"], serde_json::json!("RouteToolPath"));
        assert_eq!(panel["lines"][1]["layer"], serde_json::json!({ "Mechanical": 2 }));
        // A plain board keeps its Mechanical 1 lines: they are its board shape.
        let mut board = serde_json::json!({ "board_arrays": [], "lines": [{ "layer": { "Mechanical": 1 } }] });
        migrate_pcb_v31_v32(&mut board);
        assert_eq!(board["lines"][0]["layer"], serde_json::json!({ "Mechanical": 1 }));
    }

    #[test]
    fn a_format_32_room_on_bottom_layer_becomes_a_bottom_side_room() {
        let mut pcb = serde_json::json!({
            "shown_layers": ["TopOverlay"],
            "rooms": [
                { "name": "A", "layer": "Top", "outline": [], "components": [] },
                { "name": "B", "layer": "Bottom", "outline": [], "components": [] },
            ]
        });
        migrate_pcb_v32_v33(&mut pcb);
        assert!(pcb["rooms"][0].get("layer").is_none(), "the copper layer is gone");
        assert_eq!(pcb["rooms"][0]["bottom"], false);
        assert_eq!(pcb["rooms"][1]["bottom"], true);
        assert!(
            pcb["shown_layers"].as_array().unwrap().iter().any(|l| l == "Rooms"),
            "the layer bar lists Rooms"
        );
        let room: Room = serde_json::from_value(pcb["rooms"][1].clone()).unwrap();
        assert!(room.bottom && room.name == "B");
    }

    #[test]
    fn a_format_32_workspace_loads_its_rooms_on_their_side() {
        let mut v = as_value(&demo_workspace());
        v["format"] = 32.into();
        let mut rooms = 0;
        for p in v["projects"].as_array_mut().unwrap() {
            for d in p["docs"].as_array_mut().unwrap() {
                if let Some(pcb) = d["kind"].get_mut("Pcb") {
                    pcb["rooms"] = serde_json::json!([{ "name": "B", "layer": "Bottom", "outline": [], "components": [] }]);
                    rooms += 1;
                }
            }
        }
        assert!(rooms > 0, "the demo workspace has a board");
        let ws = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(ws.format, WORKSPACE_FORMAT);
        let mut found = 0;
        for p in &ws.projects {
            for d in &p.docs {
                if let DocKind::Pcb(pcb) = &d.kind {
                    assert!(pcb.rooms.iter().all(|r| r.bottom && r.name == "B"));
                    found += pcb.rooms.len();
                }
            }
        }
        assert_eq!(found, rooms);
    }

    #[test]
    fn a_format_31_document_file_moves_its_fab_graphics_too() {
        let graphic = serde_json::to_value(FpGraphic::Rect {
            layer: Layer::Mechanical(2),
            a: [Nm::ZERO; 2],
            b: [Nm::from_mm(1.0); 2],
            width: Nm::from_mm(0.1),
            r: Nm::ZERO,
        })
        .unwrap();
        let mut pcb = serde_json::json!({ "fp_defs": { "T": { "graphics": [graphic] } } });
        migrate_pcb_v31_v32(&mut pcb);
        assert_eq!(pcb["fp_defs"]["T"]["graphics"][0]["Rect"]["layer"], serde_json::json!("AssemblyBottom"));
    }

    #[test]
    fn a_format_19_save_reads_as_the_current_format_unchanged() {
        let mut v = as_value(&demo_workspace());
        v["format"] = 19.into();
        let ws = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(ws.format, WORKSPACE_FORMAT);
        assert_eq!(as_value(&ws), as_value(&demo_workspace()));
    }

    #[test]
    fn a_format_21_save_reads_as_format_22_with_no_page_overrides() {
        let mut v = as_value(&demo_workspace());
        v["format"] = 21.into();
        let ws = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(ws.format, WORKSPACE_FORMAT);
        assert_eq!(as_value(&ws), as_value(&demo_workspace()));
        assert!(ws.projects.iter().flat_map(|p| p.docs.iter()).all(|d| match &d.kind {
            DocKind::Sheet(s) => s.page.is_empty(),
            _ => true,
        }));
    }

    #[test]
    fn a_format_20_save_reads_as_format_21_with_no_single_drawings() {
        let mut v = as_value(&demo_workspace());
        v["format"] = 20.into();
        let ws = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(ws.format, WORKSPACE_FORMAT);
        assert_eq!(as_value(&ws), as_value(&demo_workspace()));
        assert!(ws.projects.iter().flat_map(|p| p.docs.iter()).all(|d| match &d.kind {
            DocKind::Sheet(s) => s.symbols.values().all(|sym| sym.alternates.is_empty()),
            _ => true,
        }));
    }

    #[test]
    fn a_format_22_single_drawing_part_moves_to_the_single_alternative() {
        let mut sheet = serde_json::json!({
            "symbols": { "Dual": { "single": { "pins": [], "graphics": [] } }, "R": {} },
            "parts": [
                { "symbol": "Dual", "part": 0 },
                { "symbol": "Dual", "part": 2 },
                { "symbol": "R", "part": 0 }
            ]
        });
        migrate_sheet_single(&mut sheet);
        let parts = sheet["parts"].as_array().unwrap();
        assert_eq!(parts[0]["part"], 1);
        assert_eq!(parts[0]["alt"], 1, "the single drawing is alternative 1");
        assert_eq!(parts[1]["part"], 2, "a part of the parts is untouched");
        assert!(parts[1].get("alt").is_none());
        assert!(parts[2].get("alt").is_none(), "a symbol without a single drawing is untouched");
    }

    #[test]
    fn the_demo_board_has_nets_on_some_objects() {
        let ws = demo_workspace();
        let pcb = ws.projects[1].docs[1].kind.clone();
        let DocKind::Pcb(pcb) = pcb else { panic!("second document is the board") };
        let names: Vec<&str> = pcb.nets.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["GND", "VCC", "OUT"]);
        assert_eq!(pcb.objects_on_net(pcb.net_by_name("OUT").unwrap()), (2, 1, 3));
    }

    #[test]
    fn save_then_load_round_trips() {
        let ws = demo_workspace();
        let json = serde_json::to_string_pretty(&ws).unwrap();
        let back = workspace_from_json(&json).unwrap();
        assert_eq!(as_value(&back), as_value(&ws));
    }

    #[test]
    fn a_format_24_save_reads_as_format_25_with_the_same_objects() {
        let mut v = as_value(&demo_workspace());
        v["format"] = 24.into();
        let ws = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(ws.format, WORKSPACE_FORMAT);
        assert_eq!(as_value(&ws), as_value(&demo_workspace()));
    }

    #[test]
    fn a_format_26_save_reads_as_format_27_without_directives_or_classes() {
        let mut v = as_value(&demo_workspace());
        v["format"] = 26.into();
        let ws = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(ws.format, WORKSPACE_FORMAT);
        assert!(ws.projects.iter().all(|p| p.net_classes.is_empty()));
        assert_eq!(as_value(&ws), as_value(&demo_workspace()));
    }

    #[test]
    fn directives_and_project_net_classes_round_trip() {
        let mut ws = demo_workspace();
        ws.projects[0].net_classes.push(NetClass {
            name: "Power".into(),
            track_width: Nm::from_mm(1.0),
            clearance: Nm::from_mm(0.3),
            via_dia: Nm::from_mm(1.2),
            via_hole: Nm::from_mm(0.6),
        });
        let sheet = ws
            .projects
            .iter_mut()
            .flat_map(|p| p.docs.iter_mut())
            .find_map(|d| match &mut d.kind {
                DocKind::Sheet(s) => Some(s),
                _ => None,
            })
            .expect("the demo has a schematic");
        sheet.param_sets.push(ParamSet {
            locked: false,
            pos: [20.0, 10.0],
            rot: 1,
            class: "Power".into(),
        });
        sheet.diff_marks.push(DiffPairMark {
            locked: false,
            pos: [30.0, 10.0],
            rot: 0,
        });
        let json = serde_json::to_string(&ws).unwrap();
        let back = workspace_from_json(&json).unwrap();
        assert_eq!(as_value(&back), as_value(&ws));
        assert_eq!(back.projects[0].net_classes, ws.projects[0].net_classes);
    }

    #[test]
    fn newer_format_is_rejected() {
        let mut v = as_value(&demo_workspace());
        v["format"] = 99.into();
        let err = workspace_from_json(&v.to_string()).unwrap_err();
        assert!(err.contains("newer PCBCraft"), "{err}");
    }

    #[test]
    fn a_quarter_turn_count_migrates_to_degrees_even_in_format_2() {
        // Dev builds of format 2 saved footprints with `"rot": n`; a quarter turn is 90 degrees.
        let mut v = as_value(&demo_workspace());
        let fp = &mut v["projects"][1]["docs"][1]["kind"]["Pcb"]["footprints"][0];
        fp.as_object_mut().unwrap().remove("rot_deg");
        fp["rot"] = 1.into();
        let ws = workspace_from_json(&v.to_string()).unwrap();
        let DocKind::Pcb(pcb) = &ws.projects[1].docs[1].kind else {
            panic!("second document is the board")
        };
        assert_eq!(pcb.footprints[0].rot_deg, 90.0);
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bar_layers_of_the_default_board_are_todays_layers_in_order() {
        assert_eq!(
            demo_pcb().bar_layers(),
            vec![
                Layer::Top,
                Layer::Bottom,
                Layer::TopOverlay,
                Layer::BottomOverlay,
                Layer::Mechanical(1),
                Layer::AssemblyTop,
                Layer::AssemblyBottom,
                Layer::RouteToolPath,
                Layer::MultiLayer,
                Layer::Rooms,
            ]
        );
    }

    #[test]
    fn bar_layers_list_the_mid_layers_between_top_and_bottom() {
        let mut pcb = demo_pcb();
        pcb.stackup = Stackup::with_copper_layers(4);
        assert_eq!(
            pcb.bar_layers()[..5],
            [Layer::Top, Layer::Mid(1), Layer::Mid(2), Layer::Bottom, Layer::TopOverlay]
        );
    }

    #[test]
    fn mechanical1_names_migrate_to_the_numbered_form() {
        let mut pcb = json!({
            "tracks": [{"layer": "Mechanical1", "width": 300000, "points": []}, {"layer": "Top", "width": 300000, "points": []}],
            "texts": [{"layer": "Mechanical1", "pos": [0, 0], "text": "x", "height": 1}],
            "fp_defs": {"X": {"graphics": [
                {"Line": {"layer": "Mechanical1", "a": [0, 0], "b": [1, 1], "width": 1}},
                {"Circle": {"layer": "TopOverlay", "c": [0, 0], "r": 1, "width": 1}}
            ]}}
        });
        migrate_mechanical_layer_names(&mut pcb);
        assert_eq!(pcb["tracks"][0]["layer"], json!({"Mechanical": 1}));
        assert_eq!(pcb["tracks"][1]["layer"], json!("Top"));
        assert_eq!(pcb["texts"][0]["layer"], json!({"Mechanical": 1}));
        assert_eq!(pcb["fp_defs"]["X"]["graphics"][0]["Line"]["layer"], json!({"Mechanical": 1}));
        assert_eq!(pcb["fp_defs"]["X"]["graphics"][1]["Circle"]["layer"], json!("TopOverlay"));
        let track: Track = serde_json::from_value(pcb["tracks"][0].clone()).unwrap();
        assert_eq!(track.layer, Layer::Mechanical(1));
    }

    #[test]
    fn a_board_saved_without_a_stackup_gets_the_two_layer_default() {
        let pcb: Pcb = serde_json::from_value(json!({"board_w": 1000000, "board_h": 1000000})).unwrap();
        assert_eq!(pcb.stackup, Stackup::default());
        assert_eq!(pcb.shown_layers, default_shown_layers());
    }
}

#[cfg(test)]
mod uid_tests {
    use super::*;

    /// Every part and footprint uid in document order.
    fn all_uids(ws: &Workspace) -> Vec<u64> {
        let mut out = vec![];
        for project in &ws.projects {
            for doc in &project.docs {
                match &doc.kind {
                    DocKind::Sheet(s) => out.extend(s.parts.iter().map(|p| p.uid)),
                    DocKind::Pcb(p) => out.extend(p.footprints.iter().map(|f| f.uid)),
                    _ => {}
                }
            }
        }
        out
    }

    fn assert_unique_and_set(uids: &[u64]) {
        assert!(uids.iter().all(|u| *u != 0), "a uid is 0: {uids:?}");
        let set: std::collections::BTreeSet<u64> = uids.iter().copied().collect();
        assert_eq!(set.len(), uids.len(), "duplicate uids: {uids:?}");
    }

    #[test]
    fn demo_workspace_has_unique_uids_for_every_part_and_footprint() {
        let uids = all_uids(&demo_workspace());
        assert_eq!(uids.len(), 14 + 13);
        assert_unique_and_set(&uids);
    }

    #[test]
    fn assign_uids_on_objects_without_ids_matches_the_demo_order() {
        let mut ws = demo_workspace();
        for project in &mut ws.projects {
            for doc in &mut project.docs {
                match &mut doc.kind {
                    DocKind::Sheet(s) => s.parts.iter_mut().for_each(|p| p.uid = 0),
                    DocKind::Pcb(p) => p.footprints.iter_mut().for_each(|f| f.uid = 0),
                    _ => {}
                }
            }
        }
        ws.next_id = 20;
        ws.assign_uids();
        assert_eq!(all_uids(&ws), all_uids(&demo_workspace()));
    }

    #[test]
    fn assign_uids_keeps_existing_ids_and_numbers_new_objects_after_them() {
        let mut ws = demo_workspace();
        let before = all_uids(&ws);
        let top = *before.iter().max().unwrap();
        ws.assign_uids();
        assert_eq!(all_uids(&ws), before);

        // The schematic's 14 parts come first in document order, so the new part is the 15th uid.
        let DocKind::Sheet(s) = &mut ws.projects[1].docs[0].kind else {
            panic!("first document is a schematic")
        };
        s.parts.push(part("Resistor", 0.0, 0.0, 0, "R9", "1k"));
        ws.assign_uids();
        let after = all_uids(&ws);
        assert_eq!(after.len(), before.len() + 1);
        assert_eq!(&after[..14], &before[..14]);
        assert_eq!(&after[15..], &before[14..]);
        assert!(after[14] > top);
        assert_unique_and_set(&after);
    }

    #[test]
    fn assign_uids_is_a_no_op_when_every_object_has_an_id() {
        // The app only calls it after an edit, so a call with nothing missing must change nothing.
        let mut ws = demo_workspace();
        let (before, next) = (all_uids(&ws), ws.next_id);
        ws.assign_uids();
        ws.assign_uids();
        assert_eq!(all_uids(&ws), before);
        assert_eq!(ws.next_id, next);
    }

    #[test]
    fn a_workspace_loaded_from_json_has_ids() {
        let mut v = serde_json::to_value(demo_workspace()).unwrap();
        // strip the uids as an old save would have them (the fields are absent)
        for project in v["projects"].as_array_mut().unwrap() {
            for doc in project["docs"].as_array_mut().unwrap() {
                for (kind, key) in [("Sheet", "parts"), ("Pcb", "footprints")] {
                    let list = doc
                        .get_mut("kind")
                        .and_then(|k| k.get_mut(kind))
                        .and_then(|b| b.get_mut(key))
                        .and_then(|l| l.as_array_mut());
                    for o in list.into_iter().flatten() {
                        o.as_object_mut().unwrap().remove("uid");
                    }
                }
            }
        }
        v["next_id"] = 20.into(); // what an old save held before any uid was counted
        let loaded = workspace_from_json(&v.to_string()).unwrap();
        assert_eq!(all_uids(&loaded), all_uids(&demo_workspace()));
    }
}
