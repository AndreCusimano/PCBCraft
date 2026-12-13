//! Project documents beyond schematics and boards: the project is a set of
//! documents — schematics, boards, stack-up, rules, component library, variants, output jobs,
//! drawings (Draftsman-style) and assemblies. Each can come from a general library and be saved
//! back to one (`library_store`). Contract types; behaviour lives in the project modules.

use super::Layer;
use crate::units::{Nm, Pt};
use serde::{Deserialize, Serialize};

/// Component library of one project: components, symbols and footprints used only by this
/// project. Lookup order when placing/updating: project library → general libraries → built-ins.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectLibrary {
    pub components: Vec<crate::library::LibComponent>,
    pub symbols: Vec<super::SymbolDef>,
    pub footprints: Vec<super::FootprintDef>,
    /// Component templates (part types) of the project's copies, as the general library's Templates (format 30).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub part_types: Vec<crate::part_types::PartType>,
}

/// Where a project document came from in a general library (for "Update from library").
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LibraryOrigin {
    /// General library kind/file it was taken from ("stackups", "rules", "outputs", "drawings").
    pub library: String,
    /// Item name in that library.
    pub item: String,
}

// ---------------------------------------------------------------- drawings (Draftsman-style)

/// Paper of a drawing sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawingSheet {
    /// Paper name ("A4", "A3", "Letter", ...) or "Custom".
    pub paper: String,
    pub width: Nm,
    pub height: Nm,
    pub landscape: bool,
    /// Title block fields (name → value), e.g. "Title", "Rev", "Drawn", "Date".
    pub title_block: Vec<(String, String)>,
}

impl Default for DrawingSheet {
    fn default() -> Self {
        DrawingSheet {
            paper: "A3".into(),
            width: Nm::from_mm(420.0),
            height: Nm::from_mm(297.0),
            landscape: true,
            title_block: vec![],
        }
    }
}

/// What a drawing view shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DrawViewKind {
    /// Board assembly view from the top or bottom (outline, components, designators).
    Assembly { bottom: bool },
    /// Board fabrication view (outline, holes with drill symbols, dimensions).
    Fabrication,
    /// Drill table (from `output::drill_doc`).
    DrillTable,
    /// Layer stack table (from the stack-up), with impedance profiles.
    LayerStack,
    /// Bill of materials table (variant name; empty = no variation).
    BomTable { variant: String },
    /// Isometric 3D picture of the assembly.
    Isometric,
    /// Board cross-section through a line.
    Section { a: Pt, b: Pt },
    /// Free text / notes block.
    Notes { text: String },
    /// Numbered balloons around the board of assembly view `view` (index on the same sheet), one per
    /// BOM row of `variant` (the row number is the balloon number). Its own `at`/`scale` are not used.
    BomBalloons {
        view: usize,
        #[serde(default)]
        variant: String,
    },
    /// Zoomed detail of the board view `view` (index on the same sheet): a circle of `radius` (sheet
    /// mm) around board point `center`, drawn at `scale` (sheet mm per board mm). The view's `at` is
    /// the circle's centre on the sheet. The source view shows the circle with a letter.
    Detail { view: usize, center: Pt, radius: Nm, scale: f32 },
}

impl DrawViewKind {
    /// Index of the view this kind refers to on its sheet (balloons and details).
    pub fn source_view(&self) -> Option<usize> {
        match self {
            DrawViewKind::BomBalloons { view, .. } | DrawViewKind::Detail { view, .. } => Some(*view),
            _ => None,
        }
    }

    /// Mutable access to that index, for renumbering when views are removed.
    pub fn source_view_mut(&mut self) -> Option<&mut usize> {
        match self {
            DrawViewKind::BomBalloons { view, .. } | DrawViewKind::Detail { view, .. } => Some(view),
            _ => None,
        }
    }
}

/// One placed view on a drawing sheet: its kind, source board (document id; 0 = the project's
/// first board), position of its centre on the sheet and scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawView {
    pub kind: DrawViewKind,
    #[serde(default)]
    pub board: u64,
    pub at: Pt,
    pub scale: f32,
    #[serde(default)]
    pub title: String,
}

/// Annotation on a drawing sheet (in sheet coordinates).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DrawAnnotation {
    Text {
        at: Pt,
        text: String,
        height: Nm,
    },
    Line {
        a: Pt,
        b: Pt,
        width: Nm,
    },
    /// Linear dimension between two board points of view `view`.
    Dimension {
        view: usize,
        a: Pt,
        b: Pt,
        offset: Nm,
    },
    /// Leader with a note pointing at a board point of view `view`.
    Callout {
        view: usize,
        at: Pt,
        text: String,
    },
}

/// A Draftsman-style drawing document: sheets of views and annotations, printed to PDF.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drawing {
    pub sheets: Vec<(DrawingSheet, Vec<DrawView>, Vec<DrawAnnotation>)>,
    pub origin: Option<LibraryOrigin>,
}

// ---------------------------------------------------------------- design reuse

/// A reusable block: part of a schematic and/or of a board (components, wires, tracks, vias, pours,
/// keep-outs), stored in the general library (`StoreKind::Snippets`) and pasted into designs. Placed
/// coordinates are relative to `origin`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snippet {
    pub description: String,
    pub sheet: Option<super::Sheet>,
    pub pcb: Option<super::Pcb>,
    pub origin: Pt,
}

// ---------------------------------------------------------------- assembly (board view 1)

/// What an assembly item is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AssemblySource {
    /// A board document of this workspace (by document id) — drawn as its 3D assembly.
    Board { doc: u64 },
    /// A 3D model file (STEP, WRL, STL, OBJ): enclosure, mechanical part, extra component.
    Model { path: String },
    /// The first board of another project file (shown in 3D only; not a multi-board design).
    Project { path: String },
}

/// One item of an assembly: source, position (nm), rotation (degrees about x, y, z), colour override.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssemblyItem {
    pub name: String,
    pub source: AssemblySource,
    pub offset: [Nm; 3],
    pub rot_deg: [f32; 3],
    #[serde(default)]
    pub color: Option<[u8; 4]>,
    #[serde(default = "yes")]
    pub visible: bool,
    /// A locked item is not moved by the Move/Rotate tools nor by a mate (the other item moves).
    #[serde(default)]
    pub locked: bool,
    /// A 3D snapshot of the item kept inside the document (Embed): drawn instead of the file, which is
    /// then only the origin the snapshot can be taken again from ("Update snapshot").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedded: Option<AssemblySnapshot>,
}

/// The meshes of an item stored in the assembly document: quantised, deflated, base64 in the JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssemblySnapshot {
    /// Hash of `data`: the key of the decoded meshes in the scene's cache (so a frame never hashes the data).
    pub key: u64,
    /// Triangles of all its meshes.
    pub triangles: u64,
    /// The compressed meshes (`project::asm_embed::encode`).
    pub data: SnapshotData,
}

/// Compressed snapshot bytes, shared (a clone of the document does not copy them), base64 in the JSON.
#[derive(Clone, Debug, Default)]
pub struct SnapshotData(pub std::sync::Arc<Vec<u8>>);

impl PartialEq for SnapshotData {
    fn eq(&self, o: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &o.0) || self.0 == o.0
    }
}

impl Serialize for SnapshotData {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::ux::base64_encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for SnapshotData {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        super::ux::base64_decode(&s)
            .map(|b| SnapshotData(std::sync::Arc::new(b)))
            .ok_or_else(|| serde::de::Error::custom("bad base64 in an assembly snapshot"))
    }
}

fn yes() -> bool {
    true
}

/// An assembly document: the project's board plus other 3D items around it (enclosure, other
/// boards shown as 3D). Board view 1 ("assembly") of a PCB shows the assembly that contains it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Assembly {
    pub items: Vec<AssemblyItem>,
    /// Constraints between items (solved when added or changed, see `project::tools3d::solve_mate`).
    pub mates: Vec<Mate>,
}

/// A geometric feature picked on a 3D item, in the item's own coordinates (mm, before its offset
/// and rotation), so it follows the item when the item moves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Feature3 {
    /// A vertex.
    Point { p: [f32; 3] },
    /// A straight edge from `p` to `q`.
    Line { p: [f32; 3], q: [f32; 3] },
    /// A planar face through `p` with outward normal `n`.
    Plane { p: [f32; 3], n: [f32; 3] },
    /// A cylindrical face: a point `p` on its axis, unit axis direction `d`, radius `r`.
    Cylinder { p: [f32; 3], d: [f32; 3], r: f32 },
}

/// Kind of a mate (assembly constraint).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MateKind {
    Coincident,
    Parallel,
    Perpendicular,
    Concentric,
    Distance,
    Angle,
}

/// One side of a mate: an item and a feature of it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MateRef {
    pub item: usize,
    pub feature: Feature3,
}

/// A constraint between two items: `b` is moved to satisfy it (or `a` when `b` is locked).
/// `value` is the distance (mm) of a Distance mate or the angle (degrees) of an Angle mate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mate {
    pub kind: MateKind,
    pub a: MateRef,
    pub b: MateRef,
    #[serde(default)]
    pub value: f64,
}

/// A layer reference used by documents that refer to board layers by name (stable across stacks).
pub fn layer_ref(l: Layer) -> String {
    l.name()
}
