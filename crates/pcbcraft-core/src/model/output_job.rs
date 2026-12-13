//! Output job: the list of manufacturing / documentation outputs of a project and their settings.
//! Writers live in `output/`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OutputKind {
    /// One Gerber X2 file per layer used, plus the outline.
    Gerber,
    /// Excellon drill files (plated / non-plated).
    Drill,
    PickAndPlace,
    Bom,
    /// Netlist in one of the `netlist::export` formats ("pcbcraft", "csv", "spice").
    Netlist {
        format: String,
    },
    /// Vector print of the schematics (one page per sheet).
    SchematicPdf,
    /// Vector print of the board layers.
    BoardPdf {
        layers: Vec<String>,
    },
    /// SVG of a board layer or a schematic sheet.
    Svg {
        what: String,
    },
    /// 3D model of the assembled board.
    Step,
    /// Print of a Drawing document (`DocKind::Drawing`) to PDF.
    Drawing {
        doc: u64,
    },
    /// ODB++ product model, as a .tgz.
    Odb,
    /// IPC-2581 XML.
    Ipc2581,
    /// DXF of board layers; empty list = outline + copper.
    Dxf {
        layers: Vec<String>,
    },
    /// IDF 3.0 board and library files.
    Idf,
    /// IPC-D-356 bare-board test netlist.
    Ipc356,
    /// Test point report.
    TestPoints,
}

impl OutputKind {
    /// The section of the output list the kind belongs to.
    pub fn category(&self) -> &'static str {
        match self {
            OutputKind::Gerber | OutputKind::Drill => "Fabrication",
            OutputKind::PickAndPlace | OutputKind::Bom => "Assembly",
            OutputKind::SchematicPdf | OutputKind::BoardPdf { .. } | OutputKind::Svg { .. } | OutputKind::Drawing { .. } => "Documentation",
            OutputKind::Netlist { .. } => "Netlist",
            OutputKind::Step => "3D",
            OutputKind::Odb | OutputKind::Ipc2581 | OutputKind::Dxf { .. } | OutputKind::Ipc356 => "Fabrication",
            OutputKind::Idf => "3D",
            OutputKind::TestPoints => "Assembly",
        }
    }

    /// The name of the kind as the output list shows it (also the default name of a new output).
    pub fn label(&self) -> String {
        match self {
            OutputKind::Gerber => "Gerber".into(),
            OutputKind::Drill => "NC Drill".into(),
            OutputKind::PickAndPlace => "Pick and Place".into(),
            OutputKind::Bom => "Bill of Materials".into(),
            OutputKind::Netlist { format } => format!("Netlist ({format})"),
            OutputKind::SchematicPdf => "Schematic PDF".into(),
            OutputKind::BoardPdf { .. } => "Board PDF".into(),
            OutputKind::Svg { .. } => "SVG".into(),
            OutputKind::Step => "STEP".into(),
            OutputKind::Drawing { .. } => "Draftsman Drawing".into(),
            OutputKind::Odb => "ODB++".into(),
            OutputKind::Ipc2581 => "IPC-2581".into(),
            OutputKind::Dxf { .. } => "DXF".into(),
            OutputKind::Idf => "IDF".into(),
            OutputKind::Ipc356 => "IPC-D-356 Netlist".into(),
            OutputKind::TestPoints => "Test Point Report".into(),
        }
    }
}

/// Zero suppression of coordinates: leading zeros omitted (L) or trailing zeros omitted (T).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Zeros {
    #[default]
    Leading,
    Trailing,
}

/// Which side of the board a pick-and-place list covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PnpSide {
    #[default]
    Both,
    Top,
    Bottom,
}

/// The settings of one output (format 13). Each field's default means "as before": a value that is
/// `None`, `false` or empty gives the writer's standard setting, so files saved before format 13 read
/// the same. Writers that cannot honour a field ignore it; the view shows those rows as not supported.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputSettings {
    /// Gerber and NC drill: inches instead of millimetres (false = mm).
    pub inch: bool,
    /// Coordinate format as (integer digits, decimal digits). None = the writer's (Gerber 4.6; drill 3 decimals).
    pub format: Option<(u8, u8)>,
    /// Zero suppression. None = the writer's (Gerber leading, NC drill trailing).
    pub zeros: Option<Zeros>,
    /// Gerber: layers to write, by `Layer::name`. Empty = every layer in use.
    pub layers: Vec<String>,
    /// Gerber: no X2 attributes (a plain RS-274X file).
    pub no_x2: bool,
    /// Gerber: layer the board outline is drawn on. Empty = its own Profile file.
    pub outline_layer: String,
    /// NC drill: plated and non-plated holes in one file (false = separate files, as before).
    pub merge_npth: bool,
    /// NC drill: no drill table and drill drawing files.
    pub no_drill_map: bool,
    /// Pick and place: columns in order, by name. Empty = all of them, in the standard order.
    pub columns: Vec<String>,
    /// Pick and place: text between two fields. Empty = a comma.
    pub separator: String,
    /// Pick and place: the sides covered.
    pub side: PnpSide,
    /// Bill of materials: columns in order, by name. Empty = all of them, in the standard order.
    pub bom_columns: Vec<String>,
    /// Bill of materials: one line per part instead of one per value and footprint.
    pub ungrouped: bool,
    /// Schematic prints: sheets to print, by document name. Empty = all sheets.
    pub sheets: Vec<String>,
    /// Prints: black and white instead of colour.
    pub mono: bool,
    /// STEP: the board only, without the footprint bodies.
    pub no_components: bool,
    /// STEP: the board without its drilled holes.
    pub no_holes: bool,
    /// PDF prints: pages left out, by page name (a sheet's document name, a board's name). Empty = all pages.
    pub pages_off: Vec<String>,
    /// PDF prints: grey shades instead of colour (`mono` is black and white).
    pub grey: bool,
    /// PDF prints: paper size by `PAPER_SIZES` name. Empty = each page keeps its own size (1:1, as before).
    pub paper: String,
    /// PDF prints: landscape paper (only with a paper size).
    pub landscape: bool,
    /// PDF prints: margin on the paper in mm (only with a paper size).
    pub margin_mm: f32,
    /// PDF prints: scale in percent of the page size. 0 = fit the page to the paper.
    pub scale_pct: u32,
    /// PDF prints: send the PDF to a printer when the job runs (`lp`) instead of writing it to the folder.
    pub to_printer: bool,
    /// PDF prints: the printer name, as the system lists it (`print::printers`).
    pub printer: String,
    /// PDF prints: copies sent to the printer (0 and 1 are one copy).
    pub copies: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputItem {
    pub name: String,
    pub enabled: bool,
    pub kind: OutputKind,
    /// Sub-folder of the output folder.
    #[serde(default)]
    pub folder: String,
    /// Variant name; empty = no variation.
    #[serde(default)]
    pub variant: String,
    /// The settings of the output (format 13).
    #[serde(default)]
    pub settings: OutputSettings,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct OutputJob {
    pub name: String,
    pub items: Vec<OutputItem>,
    /// Sections (`OutputKind::category` names) whose files are packed into one zip file each (format 12).
    #[serde(default)]
    pub zip_sections: Vec<String>,
}

/// One produced file: name relative to the output folder and its bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct OutFile {
    pub name: String,
    pub bytes: Vec<u8>,
}
