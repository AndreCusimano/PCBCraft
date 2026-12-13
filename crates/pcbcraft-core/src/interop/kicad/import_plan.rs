//! KiCad project import with a review step (the Import Wizard): `analyze` reads a KiCad project and lists,
//! for every component, power symbol, page layout and the stack-up, what the import will do with it, with
//! the compatible items of the PCBCraft libraries ranked as suggestions. The user changes the choices
//! (the wizard dialog or the MCP tools), then `apply` writes the new library items and builds the project:
//! the schematic sheets first, then the board.

use crate::interop::kicad::{project, uuid_hash, wks};
use crate::interop::sexpr;
use crate::interop::Imported;
use crate::library::{LibComponent, Library};
use crate::library_set;
use crate::model::symbol::{turn_vec, SymGraphic};
use crate::model::{
    DocKind, Document, FootprintDef, Layer, PinDef, PinType, PowerStyle, Project, SchDrawing, Sheet, SheetTemplate, StackKind, StackLayer, Stackup, SymbolDef,
};
use crate::power_ports::{self, Stored};
use crate::project::library_store::{self, StoreItem, StoreKind};
use crate::sheet_geom::reroute::{best_offset, reroute_pin, NetCtx, PinOutcome};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A library item proposed for a KiCad item, best first in the lists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    /// Name of the library item (component, power port, sheet template or stack-up item).
    pub name: String,
    /// Library (folder name) the item is in; empty for built-in items.
    pub library: String,
    /// 0..=100: 100 = same name and same pins/pads; under `SUGGEST_MIN` it is not proposed as the default.
    pub score: u8,
    /// Short reason shown in the wizard, e.g. "same name, same 2 pins" or "pins differ: 3 vs 2".
    pub reason: String,
}

/// Score at or above which the best candidate becomes the default choice.
pub const SUGGEST_MIN: u8 = 60;

/// What to do with one KiCad component (a symbol + footprint pair used in the project).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CompChoice {
    /// Replace it by this library component (symbol and footprint of the library).
    UseLibrary { library: String, component: String },
    /// Create a new library component from the KiCad symbol and footprint, in `library` (an existing library
    /// folder name), with `category` as its "Category" parameter.
    CreateNew { library: String, name: String, category: String },
    /// Keep the KiCad symbol and footprint inside the project only (no library item), as the plain import does.
    KeepInProject,
}

/// Which symbol drawing a replaced part keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SymbolMode {
    /// Keep the KiCad symbol drawing (the part's pins stay where the wires are); the component and footprint are
    /// the library's.
    Kicad,
    /// Use the library symbol; when its pins are elsewhere, the wires are moved to them (see `apply`).
    #[default]
    Library,
}

/// One KiCad component used in the project: the same KiCad symbol (`lib_id`) with the same footprint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompRow {
    /// KiCad `lib_id` of the symbol, e.g. "myResistor:R_10kΩ_0402".
    pub lib_id: String,
    /// KiCad footprint of the board footprints placed for it ("lib:name"; empty when not on the board).
    pub footprint: String,
    /// Designators that use it, sorted naturally (R1, R2, R10).
    pub designators: Vec<String>,
    /// Value of the first part.
    pub value: String,
    /// Number of symbol pins / footprint pads of the KiCad item.
    pub pins: usize,
    pub pads: usize,
    /// Ranked library candidates (best first, at most 12).
    pub candidates: Vec<Candidate>,
    pub choice: CompChoice,
    /// Symbol drawing used for a `UseLibrary` choice (see `SymbolMode`); `Library` for the other choices.
    #[serde(default)]
    pub symbol: SymbolMode,
    /// The library symbol of a `UseLibrary` choice has its pins at other places than the KiCad one.
    #[serde(default)]
    pub pins_differ: bool,
    /// The KiCad symbol's pins (kept so that changing the choice can recompute `pins_differ`).
    #[serde(default)]
    pub kicad_pins: Vec<PinDef>,
    /// How the library symbol's pins relate to the KiCad ones (see `fit_pins`); `Identical` unless the choice is a
    /// library component.
    #[serde(default)]
    pub fit: PinFit,
}

/// How the pins of a library symbol relate to the pins of the KiCad symbol it replaces (see `fit_pins`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum PinFit {
    /// Every pin is at the same place.
    #[default]
    Identical,
    /// Every KiCad pin, mirrored (x first, then y) and turned `rot` quarter turns, then scaled by `scale`, plus
    /// `offset`, lands on its library pin.
    Transform {
        scale: f32,
        rot: u8,
        mirror_x: bool,
        mirror_y: bool,
        offset: [f32; 2],
    },
    /// No such transform: the pins are drawn differently.
    Different,
}

/// Two pin tips are the same within this distance (sheet units).
pub const FIT_TOL: f32 = 0.01;

/// The scales `fit_pins` tries, the common ones first (a library drawn on a 100-mil grid is exactly 2x a 50-mil one).
const FIT_SCALES: [f32; 4] = [1.0, 2.0, 0.5, 4.0];

/// Finds the uniform transform that maps the KiCad symbol's pins onto the library symbol's pins. Pins are matched
/// pad to pad (a KiCad pin's pad is its number, a library pin's pad is its `pin_map` entry), every pin must have
/// a counterpart, and the transform must land every pin within `FIT_TOL`. Tried in order: identity, then scale
/// (1, 2, 0.5, 4) with mirror (none, x, y, both) and the four quarter turns; the first one that fits wins.
pub fn fit_pins(kicad: &[PinDef], lib: &[PinDef], pin_map: &[(String, String)]) -> PinFit {
    if kicad.len() != lib.len() {
        return PinFit::Different;
    }
    let pad_of = |num: &str| {
        pin_map
            .iter()
            .find(|(pin, _)| pin == num)
            .map(|(_, pad)| pad.clone())
            .unwrap_or_else(|| num.to_string())
    };
    let lib_by_pad: HashMap<String, [f32; 2]> = lib.iter().map(|p| (pad_of(&p.number), p.pos)).collect();
    let mut pairs = Vec::with_capacity(kicad.len());
    for k in kicad {
        let Some(to) = lib_by_pad.get(&pad_of(&k.number)) else {
            return PinFit::Different;
        };
        pairs.push((k.pos, *to));
    }
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() <= FIT_TOL && (a[1] - b[1]).abs() <= FIT_TOL;
    if pairs.iter().all(|(a, b)| near(*a, *b)) {
        return PinFit::Identical;
    }
    let Some(&(a0, b0)) = pairs.first() else { return PinFit::Identical };
    for scale in FIT_SCALES {
        for (mirror_x, mirror_y) in [(false, false), (true, false), (false, true), (true, true)] {
            for rot in 0..4u8 {
                let apply = |p: [f32; 2]| {
                    let mut v = p;
                    if mirror_x {
                        v[0] = -v[0];
                    }
                    if mirror_y {
                        v[1] = -v[1];
                    }
                    let v = turn_vec(v, rot);
                    [v[0] * scale, v[1] * scale]
                };
                let t0 = apply(a0);
                let offset = [b0[0] - t0[0], b0[1] - t0[1]];
                let fits = pairs.iter().all(|(a, b)| {
                    let t = apply(*a);
                    near([t[0] + offset[0], t[1] + offset[1]], *b)
                });
                if fits {
                    return PinFit::Transform {
                        scale,
                        rot,
                        mirror_x,
                        mirror_y,
                        offset,
                    };
                }
            }
        }
    }
    PinFit::Different
}

/// What to do with one KiCad power symbol (GND, +3.3V, ...).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PowerChoice {
    /// Use this PCBCraft power port (built-in or from the library's PowerPorts.json).
    UsePort { name: String },
    /// Add the KiCad power symbol to the library's power ports.
    CreateNew { library: String, name: String },
    /// Keep the KiCad symbol in the project only.
    KeepInProject,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PowerRow {
    /// KiCad `lib_id`, e.g. "myPower:GND".
    pub lib_id: String,
    /// Net name it gives (the symbol's value).
    pub net: String,
    /// How many times it is placed.
    pub count: usize,
    pub candidates: Vec<Candidate>,
    pub choice: PowerChoice,
    /// True = a KiCad symbol that is not flagged as a power symbol but looks like one (a rail such as GND or
    /// +3V3, a "power" library, one power pin and no footprint): the import recommends a PCBCraft power port.
    #[serde(default)]
    pub detected: bool,
}

/// What to do with the page layout (paper size and title block).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PageChoice {
    /// Use this sheet template of the library (`SheetTemplates`).
    UseLibrary { library: String, name: String },
    /// Read this `.kicad_wks` file and add it to `library` as sheet template `name`, then use it.
    ImportWks { path: PathBuf, library: String, name: String },
    /// No template: the built-in title block with the KiCad paper size.
    Builtin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageRow {
    /// Paper of the root sheet ("A4", "A3", ...).
    pub paper: String,
    /// `page_layout_descr_file` of the .kicad_pro ("" = KiCad default); `kicad-embed://` files are embedded in
    /// the project and can't be read (zstd), which the wizard says.
    pub drawing_sheet: String,
    /// Title block fields of the root sheet (title, date, rev, company, comment 1..9), as (key, text).
    pub title_block: Vec<(String, String)>,
    pub candidates: Vec<Candidate>,
    pub choice: PageChoice,
}

/// What to do with the board's stack-up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StackChoice {
    /// Replace it by this library stack-up item (`Stackups`); copper layers are matched by position.
    UseLibrary { library: String, name: String },
    /// Keep the KiCad stack-up and also save it in `library` as stack-up item `name` (in `folder`, may be "").
    SaveNew { library: String, name: String, folder: String },
    /// Keep the KiCad stack-up in the project only.
    KeepImported,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StackRow {
    /// Copper layer count and finished thickness (mm) of the KiCad board.
    pub copper: usize,
    pub thickness_mm: f64,
    /// One line per stack row, e.g. "Prepreg 7628 0.2104 mm Dk 4.4".
    pub summary: Vec<String>,
    pub candidates: Vec<Candidate>,
    pub choice: StackChoice,
}

/// The whole review of an import: built by `analyze`, changed by the user, carried out by `apply`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportPlan {
    /// The `.kicad_pro` file.
    pub pro: PathBuf,
    /// Project name (the .kicad_pro stem).
    pub name: String,
    /// Library folder names that can receive new items; the first is the active library.
    pub libraries: Vec<String>,
    pub components: Vec<CompRow>,
    pub powers: Vec<PowerRow>,
    pub page: PageRow,
    /// None when the project has no board.
    pub stackup: Option<StackRow>,
    /// Warnings of reading the KiCad files.
    pub warnings: Vec<String>,
    /// The factor `apply` scales every schematic sheet by, about the sheet origin (1 = as drawn; the paper keeps its
    /// size). Library symbols are not scaled; the KiCad drawings kept, and the symbols created from KiCad, are.
    #[serde(default = "unit_scale")]
    pub sheet_scale: f32,
    /// A scale most of the differing library symbols have against the KiCad ones (the library is on another grid):
    /// set when more than half of the library rows with differing pins have a transform at this scale (not 1).
    #[serde(default)]
    pub scale_suggestion: Option<f32>,
    /// The schematic sheets of the KiCad project as they are read (parts, wires, extent), for the wizard's preview
    /// and the frame estimate of `plan_issues`.
    #[serde(default)]
    pub sheets: Vec<SheetPreview>,
}

/// One KiCad sheet of the project, in sheet units (the imported geometry, before any scaling).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SheetPreview {
    /// Document name ("Power.SchDoc").
    pub name: String,
    /// Paper of the sheet ("A4").
    pub paper: String,
    pub parts: Vec<PreviewPart>,
    /// Every wire, as its points.
    pub wires: Vec<Vec<[f32; 2]>>,
    /// The box around everything drawn on the sheet (None for an empty sheet).
    pub extent: Option<([f32; 2], [f32; 2])>,
}

/// A part of a `SheetPreview`: the row it belongs to is the (KiCad symbol, footprint) pair.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PreviewPart {
    pub designator: String,
    /// KiCad `lib_id` of the part's symbol.
    pub lib_id: String,
    /// KiCad footprint of the board footprint of the part ("lib:name"; empty when none).
    pub footprint: String,
    /// The box of the part's position and pins, [min, max] in sheet units.
    pub rect: [[f32; 2]; 2],
}

fn unit_scale() -> f32 {
    1.0
}

/// The libraries `analyze` and `apply` work with: the library root folder (each sub-folder is a library,
/// see `library_set`) and the active library's name. `persist` false = nothing is written (tests use temp dirs).
#[derive(Clone, Debug)]
pub struct LibContext {
    pub root: PathBuf,
    pub active: String,
    pub persist: bool,
}

/// What `apply` did, besides the project it returns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ApplyReport {
    /// "library: component" of each component created.
    pub created: Vec<String>,
    /// "lib_id -> library: component" of each replacement.
    pub replaced: Vec<String>,
    /// Parts whose library symbol has its pins in other places than the KiCad one: their wires may not reach
    /// the pins any more (designators).
    pub moved_pins: Vec<String>,
    /// Nets of the KiCad project whose connectivity changed by the swaps ("net NAME (R1, R2)"), each with a warning.
    #[serde(default)]
    pub net_changes: Vec<String>,
    /// Sheets whose content, scaled by `ImportPlan::sheet_scale`, is bigger than the paper frame (doc names).
    #[serde(default)]
    pub out_of_frame: Vec<String>,
    /// Parts taking a library symbol with other pin tips whose moved pins were joined by wires (designators).
    #[serde(default)]
    pub rerouted: Vec<String>,
    /// Parts whose moved pins were joined by net labels, as no wire route fitted (designators).
    #[serde(default)]
    pub labelled: Vec<String>,
    /// Parts whose library symbol swap was undone (it would change a connection or a pin cannot be joined): they keep
    /// the KiCad drawing with the library component (designators).
    #[serde(default)]
    pub fell_back: Vec<String>,
}

/// Reads the KiCad project `pro` (the .kicad_pro file or its folder) and builds the plan with default choices:
/// the best candidate when its score is at least `SUGGEST_MIN`, else `CreateNew` in the active library
/// (components), `CreateNew` (powers), the best same-paper template or `Builtin` (page), and the best stack-up
/// candidate at or above `SUGGEST_MIN` or `KeepImported` (stack-up).
pub fn analyze(pro: &Path, libs: &LibContext) -> Result<ImportPlan, String> {
    let pro_file = project::pro_file(pro)?;
    let dir = parent_dir(&pro_file);
    let name = file_stem(&pro_file);
    let mut scratch = 1u64;
    let imp = project::import(&pro_file, &mut scratch)?;
    let mut warnings = imp.warnings;
    let project = imp.value;
    let json: Option<Value> = std::fs::read_to_string(&pro_file).ok().and_then(|t| serde_json::from_str(&t).ok());
    let fp_ids = board_fp_ids(&dir, &name);
    let (groups, powers) = collect(&project, &fp_ids);

    // Every library under the root (the active one first), read without writing anything.
    let names = library_names(libs);
    let mut prep: Vec<Prep> = vec![];
    for lname in &names {
        match open_read(&libs.root, lname, false) {
            Ok(lib) => {
                for item in &lib.items {
                    let sym = item.symbol.as_ref().and_then(|s| lib.symbol(s));
                    let fp = item.footprints.first().and_then(|f| lib.footprint(f));
                    prep.push(Prep {
                        library: lname.clone(),
                        comp: item.clone(),
                        sym,
                        fp,
                    });
                }
            }
            Err(e) => warnings.push(format!("Library {lname}: {e}")),
        }
    }

    // Components: one row per (KiCad symbol, board footprint) pair.
    let mut components = vec![];
    for ((lib_id, fp_lib), g) in &groups {
        let kicad_name = item_name(lib_id);
        let mut designators = g.designators.clone();
        designators.sort_by_key(|d| des_key(d));
        let candidates = rank(&prep, &g.sym, g.fp.as_ref(), kicad_name);
        let choice = match candidates.first() {
            Some(c) if c.score >= SUGGEST_MIN => CompChoice::UseLibrary {
                library: c.library.clone(),
                component: c.name.clone(),
            },
            _ => CompChoice::CreateNew {
                library: libs.active.clone(),
                name: kicad_name.to_string(),
                category: category_of(lib_id),
            },
        };
        let mut row = CompRow {
            lib_id: lib_id.clone(),
            footprint: fp_lib.clone(),
            designators,
            value: g.value.clone(),
            pins: g.sym.pins.len(),
            pads: g.fp.as_ref().map_or(0, |f| f.pads.len()),
            candidates,
            choice,
            symbol: SymbolMode::Library,
            pins_differ: false,
            kicad_pins: g.sym.pins.clone(),
            fit: PinFit::Identical,
        };
        let lib_pins = match &row.choice {
            CompChoice::UseLibrary { library, component } => prep_pins(&prep, library, component),
            _ => None,
        };
        set_symbol_state(&mut row, lib_pins.as_ref());
        components.push(row);
    }

    // Power symbols: the candidates are the power ports of the active library (built-in ones included).
    let active_power = power_ports::load(&libs.root.join(&libs.active)).0;
    let user_ports = power_ports::power_symbols(&active_power.symbols);
    let mut power_rows = vec![];
    for (lib_id, pw) in &powers {
        let net = if pw.value.is_empty() {
            item_name(lib_id).to_string()
        } else {
            pw.value.clone()
        };
        let candidates = power_candidates(&net, lib_id, &user_ports);
        let choice = match candidates.first() {
            Some(c) if c.score >= SUGGEST_MIN => PowerChoice::UsePort { name: c.name.clone() },
            _ => PowerChoice::CreateNew {
                library: libs.active.clone(),
                name: net.clone(),
            },
        };
        power_rows.push(PowerRow {
            lib_id: lib_id.clone(),
            net,
            count: pw.count,
            candidates,
            choice,
            detected: pw.detected,
        });
    }

    // Page: the root sheet's paper and title block, and the same-paper sheet templates of the libraries.
    let root_sheet = project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Sheet(s) => Some(s),
        _ => None,
    });
    let paper = root_sheet
        .map(|s| s.paper.clone())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "A4".to_string());
    let drawing_sheet = json.as_ref().and_then(|j| find_string(j, "page_layout_descr_file")).unwrap_or_default();
    let title = title_block(&dir.join(format!("{name}.kicad_sch")));
    let mut page_cands = vec![];
    for lname in &names {
        for item in library_store::items(&libs.root.join(lname), StoreKind::Templates) {
            if library_store::is_builtin(StoreKind::Templates, &item.name) {
                continue;
            }
            let Ok(tpl) = serde_json::from_value::<SheetTemplate>(item.data.clone()) else {
                continue;
            };
            if tpl.paper != paper {
                continue;
            }
            let mentions = item.name.to_uppercase().contains(&paper.to_uppercase());
            page_cands.push(Candidate {
                name: item.name.clone(),
                library: lname.clone(),
                score: if mentions { 100 } else { 80 },
                reason: if mentions {
                    format!("paper {paper}, name mentions it")
                } else {
                    format!("paper {paper}")
                },
            });
        }
    }
    sort_candidates(&mut page_cands);
    let page_choice = match page_cands.first() {
        Some(c) if c.score >= SUGGEST_MIN => PageChoice::UseLibrary {
            library: c.library.clone(),
            name: c.name.clone(),
        },
        _ => PageChoice::Builtin,
    };
    let page = PageRow {
        paper: paper.clone(),
        drawing_sheet,
        title_block: title,
        candidates: page_cands,
        choice: page_choice,
    };

    // Stack-up of the board, against the stack-ups of the libraries.
    let stackup = board_stack(&project).map(|st| {
        let mut cands = vec![];
        let mut builtin_seen = false;
        for lname in &names {
            for item in library_store::items(&libs.root.join(lname), StoreKind::Stackups) {
                let builtin = library_store::is_builtin(StoreKind::Stackups, &item.name);
                if builtin && builtin_seen {
                    continue;
                }
                builtin_seen |= builtin;
                let Ok(lib_stack) = serde_json::from_value::<Stackup>(item.data.clone()) else {
                    continue;
                };
                let (score, reason) = score_stackup(&st, &lib_stack);
                if score > 0 {
                    cands.push(Candidate {
                        name: item.name.clone(),
                        library: if builtin { String::new() } else { lname.clone() },
                        score,
                        reason,
                    });
                }
            }
        }
        sort_candidates(&mut cands);
        let choice = match cands.first() {
            Some(c) if c.score >= SUGGEST_MIN => StackChoice::UseLibrary {
                library: c.library.clone(),
                name: c.name.clone(),
            },
            _ => StackChoice::KeepImported,
        };
        StackRow {
            copper: st.copper_layers().len(),
            thickness_mm: st.total_thickness().mm64(),
            summary: stack_summary(&st),
            candidates: cands,
            choice,
        }
    });

    let scale_suggestion = suggest_scale(&components);
    let sheets = sheet_previews(&project, &fp_ids);
    Ok(ImportPlan {
        pro: pro_file,
        name,
        libraries: names,
        components,
        powers: power_rows,
        page,
        stackup,
        warnings: dedup_warnings(warnings),
        sheet_scale: 1.0,
        scale_suggestion,
        sheets,
    })
}

/// The scale most library rows with differing pins are at (see `ImportPlan::scale_suggestion`): the most common
/// transform scale other than 1 among the library rows whose pins differ, when it is more than half of them.
fn suggest_scale(rows: &[CompRow]) -> Option<f32> {
    let differing: Vec<&CompRow> = rows
        .iter()
        .filter(|r| r.pins_differ && matches!(r.choice, CompChoice::UseLibrary { .. }))
        .collect();
    let mut counts: Vec<(f32, usize)> = vec![];
    for r in &differing {
        if let PinFit::Transform { scale, .. } = r.fit {
            if scale != 1.0 {
                match counts.iter_mut().find(|(s, _)| *s == scale) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((scale, 1)),
                }
            }
        }
    }
    counts
        .into_iter()
        .filter(|(_, n)| n * 2 > differing.len())
        .max_by_key(|(_, n)| *n)
        .map(|(s, _)| s)
}

/// The sheets of the project as `SheetPreview`s (the imported geometry, before any scaling). `fp_ids` gives the
/// board footprint of each part (by uid), as `apply` finds it.
fn sheet_previews(project: &Project, fp_ids: &HashMap<u64, String>) -> Vec<SheetPreview> {
    project
        .docs
        .iter()
        .filter_map(|d| {
            let DocKind::Sheet(sheet) = &d.kind else { return None };
            let parts = sheet
                .parts
                .iter()
                .map(|p| {
                    let mut pts = vec![p.pos];
                    pts.extend(crate::sheet_geom::pins_world(sheet, p).into_iter().map(|q| [q.x, q.y]));
                    let (mut lo, mut hi) = (pts[0], pts[0]);
                    for q in pts {
                        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
                    }
                    PreviewPart {
                        designator: p.designator.clone(),
                        lib_id: base_id(&p.symbol),
                        footprint: fp_ids.get(&p.uid).cloned().unwrap_or_default(),
                        rect: [lo, hi],
                    }
                })
                .collect();
            Some(SheetPreview {
                name: d.name.clone(),
                paper: if sheet.paper.is_empty() { "A4".to_string() } else { sheet.paper.clone() },
                parts,
                wires: sheet.wires.iter().map(|w| w.points.clone()).collect(),
                extent: content_bounds(sheet),
            })
        })
        .collect()
}

/// "1 symbol" / "3 symbols".
fn counted(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// How severe an issue of the import plan is: informative, or a warning that the import may not come out as drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    Info,
    Warning,
}

/// A change that settles an issue; `apply_fix` makes it to the plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FixAction {
    /// Scale every sheet by this factor, and use the library symbols that are exactly this scale of the KiCad ones
    /// (no wire moves).
    ScaleSheets(f32),
    /// Use the library symbol for every component with differing pins: their wires are moved to its pins. Connections
    /// may change; `apply` checks them after the import.
    UseLibrarySymbols,
}

/// One problem of the import plan, with the suggested fix when there is one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub severity: Severity,
    pub text: String,
    pub fix: Option<FixAction>,
}

/// A note for the wizard under a fix's button: what the fix risks, or None when it has no risk.
pub fn fix_note(fix: &FixAction) -> Option<&'static str> {
    match fix {
        FixAction::ScaleSheets(_) => None,
        FixAction::UseLibrarySymbols => Some("may change connections; checked after import"),
    }
}

/// The scales of the library rows that are an exact transform of the KiCad symbol (scale not 1), with how many rows
/// each has, most rows first.
fn library_scales(rows: &[CompRow]) -> Vec<(f32, usize)> {
    let mut counts: Vec<(f32, usize)> = vec![];
    for r in rows.iter().filter(|r| matches!(r.choice, CompChoice::UseLibrary { .. })) {
        if let PinFit::Transform { scale, .. } = r.fit {
            if scale != 1.0 {
                match counts.iter_mut().find(|(s, _)| *s == scale) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((scale, 1)),
                }
            }
        }
    }
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    counts
}

/// The problems of `plan`, most important first: the library scales (with the fix that scales the sheets), the
/// components that keep a KiCad drawing (with the fix that uses the library symbols), the sheets that the scaling
/// makes bigger than the paper, and the warnings of the reading.
pub fn plan_issues(plan: &ImportPlan) -> Vec<Issue> {
    let mut out = vec![];
    let scales = library_scales(&plan.components);
    for &(s, n) in &scales {
        let text = format!(
            "{} {} exactly ×{s} the KiCad ones",
            counted(n, "library symbol"),
            if n == 1 { "is" } else { "are" }
        );
        // Once the sheets are scaled by this factor the fix is done.
        let fix = (plan.sheet_scale != s).then_some(FixAction::ScaleSheets(s));
        out.push(Issue {
            severity: Severity::Info,
            text,
            fix,
        });
    }
    for &(s, _) in &scales {
        let frame = |sheet: &SheetPreview| {
            let Some((lo, hi)) = sheet.extent else { return false };
            let [w, h] = crate::sheet_geom::title_block::paper_units(&sheet.paper);
            lo[0] * s < 0.0 || lo[1] * s < 0.0 || hi[0] * s > w || hi[1] * s > h
        };
        let over: Vec<&str> = plan.sheets.iter().filter(|sh| frame(sh)).map(|sh| sh.name.as_str()).collect();
        if !over.is_empty() {
            out.push(Issue {
                severity: Severity::Info,
                text: format!("Scaling ×{s} makes the sheets bigger than the {} frame: {}", plan.page.paper, over.join(", ")),
                fix: None,
            });
        }
    }
    let kept = plan
        .components
        .iter()
        .filter(|r| {
            r.pins_differ
                && r.symbol == SymbolMode::Kicad
                && matches!(r.choice, CompChoice::UseLibrary { .. })
                && !matches!(r.fit, PinFit::Transform { scale, .. } if scale != 1.0)
        })
        .count();
    if kept > 0 {
        out.push(Issue {
            severity: Severity::Warning,
            text: if kept == 1 {
                "1 component uses a different library drawing: it keeps the KiCad drawing (linked to the library component)".to_string()
            } else {
                format!(
                    "{} use a different library drawing: they keep the KiCad drawing (linked to the library component)",
                    counted(kept, "component")
                )
            },
            fix: Some(FixAction::UseLibrarySymbols),
        });
    }
    for w in &plan.warnings {
        out.push(Issue {
            severity: Severity::Warning,
            text: w.clone(),
            fix: None,
        });
    }
    out
}

/// Applies a fix to the plan: the choices it names change, the rest of the plan is kept.
pub fn apply_fix(plan: &mut ImportPlan, fix: &FixAction) {
    match fix {
        FixAction::ScaleSheets(s) => {
            plan.sheet_scale = *s;
            for row in plan.components.iter_mut() {
                if matches!(row.choice, CompChoice::UseLibrary { .. }) && matches!(row.fit, PinFit::Transform { scale, .. } if scale == *s) {
                    row.symbol = SymbolMode::Library;
                }
            }
        }
        FixAction::UseLibrarySymbols => {
            for row in plan.components.iter_mut() {
                if matches!(row.choice, CompChoice::UseLibrary { .. }) && row.pins_differ {
                    row.symbol = SymbolMode::Library;
                }
            }
        }
    }
}

/// Carries out `plan`: writes the library items it creates (and saves those libraries), then builds the
/// project, schematic sheets first, then the board, with every replacement applied. `next_id` gives document
/// ids and is advanced.
pub fn apply(plan: &ImportPlan, libs: &LibContext, next_id: &mut u64) -> Result<Imported<(Project, ApplyReport)>, String> {
    let pro_file = project::pro_file(&plan.pro)?;
    let dir = parent_dir(&pro_file);
    let Imported { value: mut project, warnings } = project::import(&pro_file, next_id)?;
    let mut warnings = warnings;
    // The project as imported, before any swap: the connectivity after the swaps is compared with it.
    let before = project.clone();
    let fp_ids = board_fp_ids(&dir, &plan.name);
    let (groups, powers) = collect(&project, &fp_ids);
    let mut cache = LibCache::new(libs);
    let mut report = ApplyReport::default();
    let scale = plan.sheet_scale;

    // 1. What each component and power symbol becomes (library items created on the way).
    let mut targets: HashMap<(String, String), Target> = HashMap::new();
    let mut modes: HashMap<(String, String), SymbolMode> = HashMap::new();
    for row in &plan.components {
        let key = (row.lib_id.clone(), row.footprint.clone());
        let Some(g) = groups.get(&key) else {
            warnings.push(format!("{}: not in the project any more; skipped", row.lib_id));
            continue;
        };
        let result = match &row.choice {
            CompChoice::KeepInProject => continue,
            CompChoice::UseLibrary { library, component } => resolve_component(&mut cache, library, component).inspect(|_| {
                report.replaced.push(format!("{} -> {library}: {component}", row.lib_id));
            }),
            CompChoice::CreateNew { library, name, category } => create_component(&mut cache, library, name, category, &row.lib_id, g, scale).inspect(|_| {
                report.created.push(format!("{library}: {name}"));
            }),
        };
        match result {
            Ok(t) => {
                modes.insert(key.clone(), row.symbol);
                targets.insert(key, t);
            }
            Err(e) => warnings.push(format!("{} kept as in KiCad: {e}", row.lib_id)),
        }
    }
    let mut ptargets: HashMap<String, SymbolDef> = HashMap::new();
    for row in &plan.powers {
        let Some(pw) = powers.get(&row.lib_id) else {
            warnings.push(format!("{}: not in the project any more; skipped", row.lib_id));
            continue;
        };
        match &row.choice {
            PowerChoice::KeepInProject => {}
            PowerChoice::UsePort { name } => {
                let active = libs.active.clone();
                match power_ports::resolve(name, &cache.power_mut(&active).symbols) {
                    Some(def) => {
                        ptargets.insert(row.lib_id.clone(), def);
                    }
                    None => warnings.push(format!("{}: no power port {name}; kept as in KiCad", row.lib_id)),
                }
            }
            PowerChoice::CreateNew { library, name } => {
                let mut sym = pw.sym.clone();
                if scale != 1.0 {
                    scale_symbol_def(&mut sym, scale);
                }
                sym.name = name.clone();
                if sym.power.is_none() {
                    // A detected symbol (not flagged as power in KiCad) becomes a real power port.
                    sym.power = Some(power_style_for(name));
                }
                let stored = cache.power_mut(library);
                match stored.symbols.iter().position(|s| s.name == *name) {
                    Some(i) => stored.symbols[i] = sym.clone(),
                    None => stored.symbols.push(sym.clone()),
                }
                ptargets.insert(row.lib_id.clone(), sym);
            }
        }
    }
    // The libraries are written before the project is built, so a failed save stops the import.
    cache.save()?;
    warnings.append(&mut cache.warnings);
    // The library items the connectivity checks read (the components the swaps take are in the cache now).
    let mut used = Library {
        dir: PathBuf::new(),
        items: vec![],
        symbols: vec![],
        footprints: vec![],
        mem_types: None,
        persist: false,
        last_error: None,
    };
    for lib in cache.libs.values() {
        used.items.extend(lib.items.iter().cloned());
    }
    // The project without documents: each sheet is checked alone, in a copy of it.
    let shell = Project {
        docs: vec![],
        ..project.clone()
    };
    // Generated label names must not be a name the project uses.
    let mut taken = names_in_use(&project, &used);

    // 2. Schematic sheets: parts take the new component and footprint names. The symbol is the library's, or the
    // KiCad drawing kept (`SymbolMode::Kicad`); with other library pins the wires are moved to them.
    let uid_key: HashMap<u64, (String, String)> = groups.iter().flat_map(|(k, g)| g.uids.iter().map(move |u| (*u, k.clone()))).collect();
    let mut moved: Vec<String> = vec![];
    // The sheets are scaled first: positions, wires and the drawings kept with their symbol definitions. The KiCad
    // definitions stay the sheets' own, so the pins read below are the scaled ones.
    if scale != 1.0 {
        for doc in project.docs.iter_mut() {
            let DocKind::Sheet(sheet) = &mut doc.kind else { continue };
            scale_sheet(sheet, scale);
            for def in sheet.symbols.values_mut() {
                scale_symbol_def(def, scale);
            }
        }
    }
    for doc in project.docs.iter_mut() {
        let doc_id = doc.id;
        let DocKind::Sheet(sheet) = &mut doc.kind else { continue };
        for i in 0..sheet.parts.len() {
            let p = sheet.parts[i].clone();
            let lib_id = base_id(&p.symbol);
            let key = (lib_id.clone(), fp_ids.get(&p.uid).cloned().unwrap_or_default());
            let (mx, my) = mirror_flags(&p.symbol);
            if let Some(t) = targets.get(&key) {
                let mode = modes.get(&key).copied().unwrap_or_default();
                let kicad_pins = sheet.symbols.get(&lib_id).map(|k| k.pins.clone()).unwrap_or_default();
                let differ = pins_moved(&kicad_pins, &t.symbol.pins);
                if mode == SymbolMode::Kicad {
                    // The KiCad drawing stays: its pins are where the wires are, and its definition already has the
                    // mirror baked in, so the part takes no mirror flags.
                    sheet.parts[i].component = t.component.clone();
                    sheet.parts[i].footprint = t.footprint_name.clone();
                    continue;
                } else {
                    if differ {
                        moved.push(p.designator.clone());
                        let out = swap_part(sheet, i, doc_id, t, (mx, my), &shell, &used, &mut taken);
                        if out.rerouted {
                            report.rerouted.push(p.designator.clone());
                        }
                        if out.labelled {
                            report.labelled.push(p.designator.clone());
                        }
                        if out.fell_back {
                            report.fell_back.push(p.designator.clone());
                        }
                        continue;
                    }
                    sheet.symbols.insert(t.symbol.name.clone(), t.symbol.clone());
                    sheet.parts[i].symbol = t.symbol.name.clone();
                    sheet.parts[i].component = t.component.clone();
                    sheet.parts[i].footprint = t.footprint_name.clone();
                    // The library symbol is not mirrored: the KiCad mirror goes on the part, so the pins are where
                    // the library draws them with the mirror.
                    sheet.parts[i].mirror_x |= mx;
                    sheet.parts[i].mirror_y |= my;
                }
            } else if let Some(def) = ptargets.get(&lib_id) {
                sheet.symbols.insert(def.name.clone(), def.clone());
                sheet.parts[i].symbol = def.name.clone();
            } else {
                continue;
            }
            sheet.parts[i].mirror_x |= mx;
            sheet.parts[i].mirror_y |= my;
        }
        if scale != 1.0 && !frame_fits(sheet) {
            report.out_of_frame.push(doc.name.clone());
        }
    }

    // 3. Board: footprints take the library footprint; pad nets stay on the pads that still exist. The parts that
    // became power ports have no board footprint.
    let converted: HashSet<u64> = powers
        .iter()
        .filter(|(lib_id, _)| ptargets.contains_key(*lib_id))
        .flat_map(|(_, p)| p.uids.iter().copied())
        .collect();
    for doc in project.docs.iter_mut() {
        let DocKind::Pcb(pcb) = &mut doc.kind else { continue };
        pcb.footprints.retain(|f| !converted.contains(&f.sch_uid));
        for f in pcb.footprints.iter_mut() {
            let Some(t) = uid_key.get(&f.sch_uid).and_then(|k| targets.get(k)) else {
                continue;
            };
            let Some(def) = t.footprint.as_ref() else {
                warnings.push(format!("{}: the library component has no footprint; the board footprint is kept", f.designator));
                continue;
            };
            pcb.fp_defs.entry(def.name.clone()).or_insert_with(|| def.clone());
            let pads: BTreeSet<&str> = def.pads.iter().map(|p| p.number.as_str()).collect();
            let lost: Vec<String> = f.pad_nets.iter().filter(|(n, _)| !pads.contains(n.as_str())).map(|(n, _)| n.clone()).collect();
            if !lost.is_empty() {
                warnings.push(format!(
                    "{}: pad {} does not exist in {}; its net is dropped",
                    f.designator,
                    lost.join(", "),
                    def.name
                ));
            }
            f.pad_nets.retain(|(n, _)| pads.contains(n.as_str()));
            f.pad_connect.retain(|(n, _)| pads.contains(n.as_str()));
            f.pad_classes.retain(|(n, _)| pads.contains(n.as_str()));
            f.footprint = def.name.clone();
            f.component = t.component.clone();
        }
    }

    // 4. Page: the template becomes a document of the project; the title block goes on the root sheet.
    let template: Option<(String, SheetTemplate)> = match &plan.page.choice {
        PageChoice::Builtin => None,
        PageChoice::UseLibrary { library, name } => {
            let found = library_store::items(&libs.root.join(library), StoreKind::Templates)
                .into_iter()
                .find(|i| i.name == *name);
            match found.map(|i| serde_json::from_value::<SheetTemplate>(i.data)) {
                Some(Ok(t)) => Some((name.clone(), t)),
                Some(Err(e)) => {
                    warnings.push(format!("template {name}: {e}; the built-in title block is used"));
                    None
                }
                None => {
                    warnings.push(format!("no template {name} in {library}; the built-in title block is used"));
                    None
                }
            }
        }
        PageChoice::ImportWks { path, library, name } => match wks::import_file(path, &plan.page.paper) {
            Ok(imp) => {
                warnings.extend(imp.warnings);
                if libs.persist {
                    if let Err(e) = wks::add_to_library(&libs.root.join(library), name, &imp.template, "") {
                        warnings.push(format!("template {name} not stored: {e}"));
                    }
                }
                Some((name.clone(), imp.template))
            }
            Err(e) => {
                warnings.push(format!("worksheet {}: {e}; the built-in title block is used", path.display()));
                None
            }
        },
    };
    if let Some((name, tpl)) = template {
        let id = *next_id;
        *next_id += 1;
        let pos = project.docs.iter().take_while(|d| matches!(d.kind, DocKind::Sheet(_))).count();
        project.docs.insert(
            pos,
            Document {
                id,
                name: format!("{name}.SchTpl"),
                kind: DocKind::SheetTemplate(Box::new(tpl)),
            },
        );
        project.sheet_template = Some(id);
    }
    if let Some(root) = project.docs.iter_mut().find_map(|d| match &mut d.kind {
        DocKind::Sheet(s) => Some(s),
        _ => None,
    }) {
        apply_title(root, &plan.page.title_block);
    }

    // 5. Stack-up: the board and its stack-up document take the library stack, or the KiCad one is saved.
    if let Some(row) = &plan.stackup {
        match &row.choice {
            StackChoice::KeepImported => {}
            StackChoice::UseLibrary { library, name } => {
                let found = library_store::items(&libs.root.join(library), StoreKind::Stackups)
                    .into_iter()
                    .find(|i| i.name == *name);
                match found.map(|i| serde_json::from_value::<Stackup>(i.data)) {
                    Some(Ok(mut lib_stack)) => {
                        let kicad_copper = board_stack(&project).map(|s| s.copper_layers()).unwrap_or_default();
                        let lib_copper = lib_stack.copper_layers();
                        if kicad_copper.len() != lib_copper.len() {
                            warnings.push(format!(
                                "stack-up {name} has {} copper layers, the board {}: the KiCad stack-up is kept",
                                lib_copper.len(),
                                kicad_copper.len()
                            ));
                        } else {
                            remap_layers(&mut lib_stack, &lib_copper, &kicad_copper);
                            set_board_stack(&mut project, &lib_stack);
                        }
                    }
                    _ => warnings.push(format!("no stack-up {name} in {library}: the KiCad stack-up is kept")),
                }
            }
            StackChoice::SaveNew { library, name, folder } => {
                if libs.persist {
                    if let Some(st) = board_stack(&project) {
                        let saved = serde_json::to_value(&st).map_err(|e| e.to_string()).and_then(|data| {
                            library_store::save_item(
                                &libs.root.join(library),
                                StoreKind::Stackups,
                                StoreItem {
                                    name: name.clone(),
                                    description: "Imported from KiCad".into(),
                                    data,
                                    folder: folder.clone(),
                                },
                            )
                        });
                        if let Err(e) = saved {
                            warnings.push(format!("stack-up {name} not saved: {e}"));
                        }
                    }
                }
            }
        }
    }

    report.moved_pins = moved;
    report.moved_pins.sort();
    report.moved_pins.dedup();

    // 6. Connectivity: the nets of the project as imported (before the swaps) against the result, with pads
    // through the library pin maps of the components used.
    let none = Library {
        dir: PathBuf::new(),
        items: vec![],
        symbols: vec![],
        footprints: vec![],
        mem_types: None,
        persist: false,
        last_error: None,
    };
    let before_nl = crate::netlist::extract(&before, &none);
    let after_nl = crate::netlist::extract(&project, &used);
    report.net_changes = connectivity_changes(&before_nl, &after_nl);
    for c in &report.net_changes {
        warnings.push(format!("Connectivity changed: {c}"));
    }
    Ok(Imported {
        value: (project, report),
        warnings: dedup_warnings(warnings),
    })
}

/// Score 0..=100 of library symbol + footprint against a KiCad symbol + footprint (see `Candidate::score`).
pub fn score_component(
    kicad_sym: &SymbolDef,
    kicad_fp: Option<&FootprintDef>,
    lib_name: &str,
    kicad_name: &str,
    lib_sym: Option<&SymbolDef>,
    lib_fp: Option<&FootprintDef>,
) -> (u8, String) {
    let kp = pin_numbers(Some(kicad_sym));
    let lp = pin_numbers(lib_sym);
    let pads_same = match (kicad_fp, lib_fp) {
        (Some(a), Some(b)) => Some(pad_numbers(Some(a)) == pad_numbers(Some(b))),
        _ => None,
    };
    let same_pins = lib_sym.is_some() && kp == lp;
    if lib_name == kicad_name && same_pins && pads_same != Some(false) {
        // Exact: the same name and the same pins (and pads, when both have a footprint).
        return (100, "same name, same pins and pads".into());
    }

    let mut score = 0u32;
    let mut why: Vec<String> = vec![];
    let kn = kicad_name.to_lowercase();
    let ln = lib_name.to_lowercase();
    if !kn.is_empty() && ln == kn {
        score += 40;
        why.push("same name".into());
    } else if !kn.is_empty() && !ln.is_empty() && (ln.contains(&kn) || kn.contains(&ln)) {
        score += 20;
        why.push("similar name".into());
    }
    let shared = tokens(kicad_name).intersection(&tokens(lib_name)).count();
    if shared > 0 {
        score += (shared as u32 * 10).min(20);
        why.push(format!("{shared} shared name part(s)"));
    }
    if same_pins {
        score += 25;
        why.push(format!("same {} pins", kp.len()));
    } else {
        why.push(format!("pins differ: {} vs {}", kp.len(), lp.len()));
    }
    if let Some(ls) = lib_sym {
        let mut kn_pins: Vec<&str> = kicad_sym.pins.iter().map(|p| p.name.as_str()).collect();
        let mut ln_pins: Vec<&str> = ls.pins.iter().map(|p| p.name.as_str()).collect();
        kn_pins.sort_unstable();
        ln_pins.sort_unstable();
        if !kn_pins.is_empty() && kn_pins == ln_pins {
            score += 10;
            why.push("same pin names".into());
        }
        if !kicad_sym.prefix.is_empty() && kicad_sym.prefix.eq_ignore_ascii_case(&ls.prefix) {
            score += 5;
            why.push(format!("same prefix {}", kicad_sym.prefix));
        }
    }
    if pads_same == Some(true) {
        score += 15;
        why.push("same pads".into());
    }
    let reason = if why.is_empty() { "no match".to_string() } else { why.join(", ") };
    (score.min(100) as u8, reason)
}

/// Score 0..=100 of a library stack-up against the KiCad one.
pub fn score_stackup(kicad: &Stackup, lib: &Stackup) -> (u8, String) {
    let kc = kicad.copper_layers().len();
    let lc = lib.copper_layers().len();
    if kc != lc {
        return (0, format!("copper layers differ: {kc} vs {lc}"));
    }
    let kt = kicad.total_thickness().mm64();
    let lt = lib.total_thickness().mm64();
    let diff = (kt - lt).abs();
    let thickness = if diff <= 0.02 {
        30.0
    } else if diff >= 0.3 {
        0.0
    } else {
        30.0 * (0.3 - diff) / (0.3 - 0.02)
    };
    let kd = dielectrics(kicad);
    let ld = dielectrics(lib);
    let n = kd.len().max(ld.len());
    let matched = kd
        .iter()
        .zip(ld.iter())
        .filter(|(a, b)| {
            let (ta, tb) = (a.thickness.mm64(), b.thickness.mm64());
            (ta - tb).abs() <= 0.05 * ta.max(tb) && (a.dk - b.dk).abs() <= 0.1
        })
        .count();
    let rows = if n == 0 { 20.0 } else { 20.0 * matched as f64 / n as f64 };
    let score = (50.0 + thickness + rows).round().clamp(0.0, 100.0) as u8;
    let verdict = if matched == n { "dielectrics match" } else { "dielectrics differ" };
    (score, format!("{kc} layers, {kt:.3} vs {lt:.3} mm, {verdict}"))
}

/// Whether a KiCad symbol that is not flagged as power is a power symbol in practice: its library nickname or
/// name says power/pwr, it has exactly one power-type pin and no board footprint, or its value or name is a
/// typical rail (GND, VCC, +3V3, +5V, ...).
fn detected_power(lib_id: &str, sym: &SymbolDef, value: &str, has_fp: bool) -> bool {
    let named = [nickname(lib_id), item_name(lib_id)].iter().any(|s| {
        let s = s.to_lowercase();
        s.contains("power") || s.contains("pwr")
    });
    let power_pins = sym.pins.iter().filter(|p| p.ptype == PinType::Power).count();
    let one_power_pin = power_pins == 1 && !has_fp;
    named || one_power_pin || is_rail(value) || is_rail(item_name(lib_id))
}

/// A typical rail name: ground, a supply (VCC, VDD, VBUS, ...) or a positive or negative voltage (+3V3, +5V, -12V).
fn is_rail(name: &str) -> bool {
    const FIXED: [&str; 14] = [
        "GND", "AGND", "DGND", "PGND", "VCC", "VDD", "VSS", "VEE", "VBUS", "VBAT", "VIN", "VPP", "VREF", "VSYS",
    ];
    let up = name.trim().to_uppercase();
    if up.is_empty() {
        return false;
    }
    FIXED.contains(&up.as_str()) || ((up.starts_with('+') || up.starts_with('-')) && up.contains('V') && up.chars().any(|c| c.is_ascii_digit()))
}

/// Ground-type power style for ground-like names, else the plain power style.
fn power_style_for(name: &str) -> PowerStyle {
    if name.to_uppercase().contains("GND") {
        PowerStyle::Ground
    } else {
        PowerStyle::Power
    }
}

fn dielectrics(s: &Stackup) -> Vec<&StackLayer> {
    s.layers.iter().filter(|l| l.kind == StackKind::Dielectric).collect()
}

// ---------------------------------------------------------------- helpers

/// A library component with its symbol and footprint looked up, for ranking.
struct Prep {
    library: String,
    comp: LibComponent,
    sym: Option<SymbolDef>,
    fp: Option<FootprintDef>,
}

/// The KiCad parts of one (symbol, board footprint) pair.
struct GroupRef {
    sym: SymbolDef,
    fp_key: Option<String>,
    fp: Option<FootprintDef>,
    designators: Vec<String>,
    value: String,
    uids: Vec<u64>,
}

/// The KiCad power symbols of one lib_id.
struct PowerRef {
    sym: SymbolDef,
    count: usize,
    value: String,
    /// Not flagged as a power symbol by KiCad: detected by `detected_power`.
    detected: bool,
    uids: Vec<u64>,
}

/// What a KiCad component becomes in `apply`.
struct Target {
    symbol: SymbolDef,
    footprint: Option<FootprintDef>,
    /// Name of the library footprint on the board ("" when none).
    footprint_name: String,
    component: String,
    /// Symbol pin -> pad of the library component (empty: each pad has the number of its pin).
    pin_map: Vec<(String, String)>,
}

fn parent_dir(file: &Path) -> PathBuf {
    file.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

fn file_stem(file: &Path) -> String {
    file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Libraries that can receive items: the active one first, then the others under the root.
fn library_names(libs: &LibContext) -> Vec<String> {
    let mut out = vec![libs.active.clone()];
    for n in library_set::scan(&libs.root) {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Reads a library folder's components, symbols and footprints. Nothing is written unless `persist`.
fn open_read(root: &Path, name: &str, persist: bool) -> Result<Library, String> {
    let dir = root.join(name);
    let c = Library::read_files(&dir)?;
    Ok(Library {
        dir,
        items: c.components,
        symbols: c.symbols,
        footprints: c.footprints,
        mem_types: None,
        persist,
        last_error: None,
    })
}

/// The libraries and power ports `apply` touches, loaded once and written at the end (only when persisting).
struct LibCache {
    root: PathBuf,
    persist: bool,
    libs: BTreeMap<String, Library>,
    dirty: BTreeSet<String>,
    powers: BTreeMap<String, Stored>,
    power_dirty: BTreeSet<String>,
    warnings: Vec<String>,
}

impl LibCache {
    fn new(libs: &LibContext) -> Self {
        LibCache {
            root: libs.root.clone(),
            persist: libs.persist,
            libs: BTreeMap::new(),
            dirty: BTreeSet::new(),
            powers: BTreeMap::new(),
            power_dirty: BTreeSet::new(),
            warnings: vec![],
        }
    }

    fn load(&mut self, name: &str) -> Result<(), String> {
        if !self.libs.contains_key(name) {
            let lib = open_read(&self.root, name, self.persist)?;
            self.libs.insert(name.to_string(), lib);
        }
        Ok(())
    }

    fn lib(&mut self, name: &str) -> Result<&Library, String> {
        self.load(name)?;
        Ok(&self.libs[name])
    }

    fn lib_mut(&mut self, name: &str) -> Result<&mut Library, String> {
        self.load(name)?;
        self.dirty.insert(name.to_string());
        Ok(self.libs.get_mut(name).expect("loaded above"))
    }

    fn power_mut(&mut self, name: &str) -> &mut Stored {
        if !self.powers.contains_key(name) {
            let (stored, warnings) = power_ports::load(&self.root.join(name));
            self.warnings.extend(warnings);
            self.powers.insert(name.to_string(), stored);
        }
        self.power_dirty.insert(name.to_string());
        self.powers.get_mut(name).expect("inserted above")
    }

    fn save(&mut self) -> Result<(), String> {
        if !self.persist {
            return Ok(());
        }
        for name in &self.dirty {
            if let Some(lib) = self.libs.get_mut(name) {
                lib.save()?;
            }
        }
        for name in &self.power_dirty {
            if let Some(stored) = self.powers.get(name) {
                power_ports::save(&self.root.join(name), stored)?;
            }
        }
        Ok(())
    }
}

/// Target of a component that stays a library component: its symbol and footprint as the library has them.
fn resolve_component(cache: &mut LibCache, library: &str, component: &str) -> Result<Target, String> {
    let lib = cache.lib(library)?;
    let c = lib
        .component(component)
        .cloned()
        .ok_or_else(|| format!("no component {component} in {library}"))?;
    let sym_name = c.symbol.clone().ok_or_else(|| format!("{component} has no symbol"))?;
    let symbol = lib.symbol(&sym_name).ok_or_else(|| format!("symbol {sym_name} not found"))?;
    let (footprint, footprint_name) = match c.footprints.first().and_then(|f| lib.footprint(f).map(|d| (d, f.clone()))) {
        Some((def, name)) => (Some(def), name),
        None => (None, String::new()),
    };
    Ok(Target {
        symbol,
        footprint,
        footprint_name,
        component: component.to_string(),
        pin_map: c.pin_map.clone(),
    })
}

/// Adds the KiCad symbol and footprint to `library` as component `name`, and returns them as the target.
fn create_component(cache: &mut LibCache, library: &str, name: &str, category: &str, lib_id: &str, g: &GroupRef, scale: f32) -> Result<Target, String> {
    let mut symbol = g.sym.clone();
    if scale != 1.0 {
        // The new symbol is drawn at the scale of the sheets it is placed on.
        scale_symbol_def(&mut symbol, scale);
    }
    symbol.name = name.to_string();
    let footprint = g.fp.clone();
    let footprint_name = footprint.as_ref().map(|f| f.name.clone()).unwrap_or_default();
    let comp = LibComponent {
        name: name.to_string(),
        description: g.sym.description.clone(),
        symbol: Some(name.to_string()),
        footprints: if footprint_name.is_empty() { vec![] } else { vec![footprint_name.clone()] },
        pin_map: vec![],
        value: g.value.clone(),
        params: vec![
            ("Category".to_string(), category.to_string()),
            ("KiCad Library".to_string(), nickname(lib_id).to_string()),
        ],
        net_tie: false,
        pin_swap: vec![],
        gate_swap: false,
        component_type: String::new(),
        pin_maps: vec![],
        links: vec![],
        alt_symbols: vec![],
        buy_links: vec![],
        symbol_alt: 0,
    };
    let lib = cache.lib_mut(library)?;
    upsert_def(&mut lib.symbols, symbol.clone(), |d| &d.name);
    if let Some(f) = &footprint {
        upsert_def(&mut lib.footprints, f.clone(), |d| &d.name);
    }
    match lib.find(name) {
        Some(i) => lib.items[i] = comp,
        None => lib.items.push(comp),
    }
    Ok(Target {
        symbol,
        footprint,
        footprint_name,
        component: name.to_string(),
        pin_map: vec![],
    })
}

/// Scales the geometry of a sheet by `s` about its origin (sheet units): part positions and the offsets of their
/// texts, wires, junctions, labels, ports, off-sheet connectors, buses, sheet symbols, notes, texts and drawings. Text
/// sizes and line widths keep their size; the symbol definitions are left to `scale_symbol_def`.
pub fn scale_sheet(sheet: &mut Sheet, s: f32) {
    let p = |v: &mut [f32; 2]| {
        v[0] *= s;
        v[1] *= s;
    };
    for part in sheet.parts.iter_mut() {
        p(&mut part.pos);
        for v in [&mut part.designator_offset, &mut part.comment_offset].into_iter().flatten() {
            p(v);
        }
    }
    for w in sheet.wires.iter_mut() {
        w.points.iter_mut().for_each(p);
    }
    for l in sheet.labels.iter_mut() {
        p(&mut l.pos);
    }
    for j in sheet.junctions.iter_mut() {
        p(&mut j.pos);
    }
    for n in sheet.no_ercs.iter_mut() {
        p(&mut n.pos);
    }
    for m in sheet.param_sets.iter_mut() {
        p(&mut m.pos);
    }
    for m in sheet.diff_marks.iter_mut() {
        p(&mut m.pos);
    }
    for port in sheet.ports.iter_mut() {
        p(&mut port.pos);
        port.width *= s;
    }
    for o in sheet.off_sheets.iter_mut() {
        p(&mut o.pos);
    }
    for b in sheet.buses.iter_mut() {
        b.points.iter_mut().for_each(p);
    }
    for e in sheet.bus_entries.iter_mut() {
        p(&mut e.a);
        p(&mut e.b);
    }
    for sym in sheet.sheet_symbols.iter_mut() {
        p(&mut sym.pos);
        p(&mut sym.size);
        for e in sym.entries.iter_mut() {
            e.offset *= s;
            if let Some(len) = &mut e.len {
                *len *= s;
            }
        }
    }
    for t in sheet.texts.iter_mut() {
        p(&mut t.pos);
    }
    for n in sheet.notes.iter_mut() {
        p(&mut n.min);
        p(&mut n.max);
    }
    for d in sheet.drawings.iter_mut() {
        scale_drawing(d, s);
    }
}

/// Scales one drawing object's points, boxes and radii by `s` (line widths keep their size).
fn scale_drawing(d: &mut SchDrawing, s: f32) {
    let p = |v: &mut [f32; 2]| {
        v[0] *= s;
        v[1] *= s;
    };
    match d {
        SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. } | SchDrawing::Bezier { points, .. } => points.iter_mut().for_each(p),
        SchDrawing::Rect { min, max, .. } | SchDrawing::Image { min, max, .. } => {
            p(min);
            p(max);
        }
        SchDrawing::RoundRect { min, max, rx, ry, .. } => {
            p(min);
            p(max);
            *rx *= s;
            *ry *= s;
        }
        SchDrawing::Ellipse { c, r, .. } | SchDrawing::EllArc { c, r, .. } => {
            p(c);
            p(r);
        }
        SchDrawing::Arc { c, r, .. } | SchDrawing::Circle { c, r, .. } => {
            p(c);
            *r *= s;
        }
    }
}

/// Scales a symbol definition by `s` about its origin: pins (tips and drawn length), part offsets, boxes and every
/// graphic (text sizes and stroke widths keep their size). Alternatives are scaled too.
pub fn scale_symbol_def(def: &mut SymbolDef, s: f32) {
    scale_symbol_parts(&mut def.pins, &mut def.graphics, &mut def.bbox, &mut def.part_offsets, s);
    for alt in def.alternates.iter_mut() {
        scale_symbol_parts(&mut alt.pins, &mut alt.graphics, &mut alt.bbox, &mut alt.part_offsets, s);
    }
}

fn scale_symbol_parts(pins: &mut [PinDef], graphics: &mut [SymGraphic], bbox: &mut [[f32; 2]; 2], offsets: &mut [[f32; 2]], s: f32) {
    let p = |v: &mut [f32; 2]| {
        v[0] *= s;
        v[1] *= s;
    };
    for pin in pins.iter_mut() {
        p(&mut pin.pos);
        pin.len *= s;
    }
    bbox.iter_mut().for_each(p);
    offsets.iter_mut().for_each(p);
    for g in graphics.iter_mut() {
        match g {
            SymGraphic::Line { a, b, .. } => {
                p(a);
                p(b);
            }
            SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. } | SymGraphic::Bezier { pts, .. } => pts.iter_mut().for_each(p),
            SymGraphic::Rect { min, max, r, .. } => {
                p(min);
                p(max);
                *r *= s;
            }
            SymGraphic::Circle { c, r, .. } | SymGraphic::Arc { c, r, .. } => {
                p(c);
                *r *= s;
            }
            SymGraphic::Ellipse { c, r, .. } | SymGraphic::EllArc { c, r, .. } => {
                p(c);
                p(r);
            }
            SymGraphic::Text { pos, .. } => p(pos),
        }
    }
}

/// Whether the content of a sheet lies inside its paper frame (the frame starts at the sheet origin).
fn frame_fits(sheet: &Sheet) -> bool {
    let Some((lo, hi)) = content_bounds(sheet) else { return true };
    let frame = crate::sheet_geom::paper_rect(sheet, 1.0);
    lo[0] >= 0.0 && lo[1] >= 0.0 && hi[0] <= frame.max.x && hi[1] <= frame.max.y
}

/// The box around everything drawn on a sheet, in sheet units (None for an empty sheet). Parts count with their pins.
pub fn content_bounds(sheet: &Sheet) -> Option<([f32; 2], [f32; 2])> {
    let mut pts: Vec<[f32; 2]> = vec![];
    for part in &sheet.parts {
        pts.push(part.pos);
        pts.extend(crate::sheet_geom::pins_world(sheet, part).into_iter().map(|q| [q.x, q.y]));
    }
    for w in &sheet.wires {
        pts.extend(w.points.iter().copied());
    }
    pts.extend(sheet.labels.iter().map(|l| l.pos));
    pts.extend(sheet.junctions.iter().map(|j| j.pos));
    pts.extend(sheet.no_ercs.iter().map(|n| n.pos));
    pts.extend(sheet.ports.iter().map(|p| p.pos));
    pts.extend(sheet.off_sheets.iter().map(|o| o.pos));
    for b in &sheet.buses {
        pts.extend(b.points.iter().copied());
    }
    for e in &sheet.bus_entries {
        pts.push(e.a);
        pts.push(e.b);
    }
    for s in &sheet.sheet_symbols {
        pts.push(s.pos);
        pts.push([s.pos[0] + s.size[0], s.pos[1] + s.size[1]]);
    }
    pts.extend(sheet.texts.iter().map(|t| t.pos));
    for n in &sheet.notes {
        pts.push(n.min);
        pts.push(n.max);
    }
    for d in &sheet.drawings {
        pts.extend(drawing_points(d));
    }
    let first = *pts.first()?;
    let (mut lo, mut hi) = (first, first);
    for q in pts {
        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
    }
    Some((lo, hi))
}

/// The corners and centres of a drawing object, for its extent (radii are taken around the centres).
fn drawing_points(d: &SchDrawing) -> Vec<[f32; 2]> {
    match d {
        SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. } | SchDrawing::Bezier { points, .. } => points.clone(),
        SchDrawing::Rect { min, max, .. } | SchDrawing::RoundRect { min, max, .. } | SchDrawing::Image { min, max, .. } => vec![*min, *max],
        SchDrawing::Ellipse { c, r, .. } | SchDrawing::EllArc { c, r, .. } => vec![[c[0] - r[0], c[1] - r[1]], [c[0] + r[0], c[1] + r[1]]],
        SchDrawing::Arc { c, r, .. } | SchDrawing::Circle { c, r, .. } => vec![[c[0] - r, c[1] - r], [c[0] + r, c[1] + r]],
    }
}

/// Two points are the same point (positions from different float paths differ by rounding only).
const SAME_PT: f32 = 0.01;

fn same_pt(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() < SAME_PT && (a[1] - b[1]).abs() < SAME_PT
}

/// The pins of a placed part in sheet coordinates, as (pin number, tip), in definition order.
fn pin_table(sheet: &Sheet, p: &crate::model::Part) -> Vec<(String, [f32; 2])> {
    let Some(def) = sheet.symbol_of(p) else { return vec![] };
    let numbers: Vec<String> = def.view(p.alt, p.part).pins.iter().map(|pd| pd.number.clone()).collect();
    numbers
        .into_iter()
        .zip(crate::sheet_geom::pins_world(sheet, p).into_iter().map(|q| [q.x, q.y]))
        .collect()
}

/// The pins of part `i` as (pad, tip): a pin's pad is the one its pin map gives it (its number when the map has none).
fn pads(sheet: &Sheet, i: usize, pin_map: &[(String, String)]) -> Vec<(String, [f32; 2])> {
    let p = sheet.parts[i].clone();
    pin_table(sheet, &p)
        .into_iter()
        .map(|(num, at)| {
            let pad = pin_map
                .iter()
                .find(|(pin, _)| *pin == num)
                .map(|(_, pad)| pad.clone())
                .unwrap_or_else(|| num.clone());
            (pad, at)
        })
        .collect()
}

fn set_component(sheet: &mut Sheet, i: usize, t: &Target) {
    sheet.parts[i].component = t.component.clone();
    sheet.parts[i].footprint = t.footprint_name.clone();
}

/// The netlist of one sheet of the project, alone: `shell` is the project without its documents.
fn sheet_netlist(sheet: &Sheet, doc: u64, shell: &Project, used: &Library) -> crate::netlist::Netlist {
    let mut project = shell.clone();
    project.docs.push(Document {
        id: doc,
        name: String::new(),
        kind: DocKind::Sheet(Box::new(sheet.clone())),
    });
    crate::netlist::extract(&project, used)
}

/// Every net name, and every label, port and off-sheet name, of the project.
fn names_in_use(project: &Project, used: &Library) -> HashSet<String> {
    let mut names: HashSet<String> = crate::netlist::extract(project, used).nets.into_iter().map(|n| n.name).collect();
    for doc in &project.docs {
        if let DocKind::Sheet(s) = &doc.kind {
            names.extend(s.labels.iter().map(|l| l.text.clone()));
            names.extend(s.ports.iter().map(|p| p.name.clone()));
            names.extend(s.off_sheets.iter().map(|o| o.name.clone()));
        }
    }
    names
}

/// What `swap_part` did with one part.
#[derive(Clone, Copy, Debug, Default)]
struct SwapOutcome {
    /// Some moved pin is joined by a wire.
    rerouted: bool,
    /// Some moved pin is joined by net labels.
    labelled: bool,
    /// The swap was undone: the part keeps the KiCad drawing.
    fell_back: bool,
}

/// Gives part `i` of the sheet of document `doc` the library symbol `t`, and joins its moved pins again
/// (`sheet::reroute`). Transactional: the connectivity of the sheet is compared with the sheet before the swap (the
/// part taking its new component, so that the pads read as they will), and a moved pin that cannot be joined also
/// undoes it. Then the sheet is restored and the part takes the KiCad drawing with the library component, as
/// `SymbolMode::Kicad` does.
#[allow(clippy::too_many_arguments)]
fn swap_part(
    sheet: &mut Sheet,
    i: usize,
    doc: u64,
    t: &Target,
    mirror: (bool, bool),
    shell: &Project,
    used: &Library,
    taken: &mut HashSet<String>,
) -> SwapOutcome {
    let snap = sheet.clone();
    let mut base = snap.clone();
    set_component(&mut base, i, t);
    let base_nl = sheet_netlist(&base, doc, shell, used);
    let mut ctx = NetCtx::build(&snap, &base_nl, i, taken.clone());
    let old = pads(sheet, i, &[]);
    sheet.symbols.insert(t.symbol.name.clone(), t.symbol.clone());
    sheet.parts[i].symbol = t.symbol.name.clone();
    set_component(sheet, i, t);
    // The library symbol is not mirrored: the KiCad mirror goes on the part before the new pins are read.
    sheet.parts[i].mirror_x |= mirror.0;
    sheet.parts[i].mirror_y |= mirror.1;
    let shift = best_offset(&old, &pads(sheet, i, &t.pin_map));
    sheet.parts[i].pos = [sheet.parts[i].pos[0] + shift[0], sheet.parts[i].pos[1] + shift[1]];
    let new = pads(sheet, i, &t.pin_map);
    ctx.add_pins(&new);
    let mut out = SwapOutcome::default();
    let mut failed = false;
    for (pad, old_tip) in &old {
        let Some((_, new_tip)) = new.iter().find(|(p, _)| p == pad) else { continue };
        if same_pt(*old_tip, *new_tip) {
            continue;
        }
        match reroute_pin(sheet, i, pad, *old_tip, *new_tip, &mut ctx) {
            PinOutcome::Wired => out.rerouted = true,
            PinOutcome::Labelled => out.labelled = true,
            PinOutcome::Failed => failed = true,
        }
    }
    let after = sheet_netlist(sheet, doc, shell, used);
    if failed || !connectivity_changes(&base_nl, &after).is_empty() {
        *sheet = snap;
        set_component(sheet, i, t);
        return SwapOutcome {
            fell_back: true,
            ..SwapOutcome::default()
        };
    }
    *taken = ctx.taken;
    out
}

/// The library symbol's pins and the pin map of `library`'s `component`, from the `prep` items read by `analyze`.
/// A library symbol's pins and its component's pin map.
type LibPins = (Vec<PinDef>, Vec<(String, String)>);

fn prep_pins(prep: &[Prep], library: &str, component: &str) -> Option<LibPins> {
    let p = prep.iter().find(|p| p.library == library && p.comp.name == component)?;
    Some((p.sym.as_ref()?.pins.clone(), p.comp.pin_map.clone()))
}

/// Sets `pins_differ`, `fit` and the default `symbol` of a row from its choice: a library symbol with other pins keeps
/// the KiCad drawing by default, any other choice uses the library symbol. `lib` is the library symbol's pins and pin map.
fn set_symbol_state(row: &mut CompRow, lib: Option<&LibPins>) {
    let library = matches!(row.choice, CompChoice::UseLibrary { .. });
    row.pins_differ = library && lib.is_some_and(|(l, _)| pins_moved(&row.kicad_pins, l));
    row.fit = match lib {
        Some((l, map)) if library => fit_pins(&row.kicad_pins, l, map),
        _ => PinFit::Identical,
    };
    row.symbol = if row.pins_differ { SymbolMode::Kicad } else { SymbolMode::Library };
}

/// Recomputes `pins_differ` and the default `symbol` of every row from its choice, after the wizard changed some
/// choices. Each library is read once.
pub fn refresh_symbol_states(rows: &mut [CompRow], libs: &LibContext) {
    let mut cache: HashMap<String, Option<Library>> = HashMap::new();
    for row in rows.iter_mut() {
        let lib_pins = match &row.choice {
            CompChoice::UseLibrary { library, component } => {
                let lib = cache.entry(library.clone()).or_insert_with(|| open_read(&libs.root, library, false).ok());
                lib.as_ref().and_then(|lib| {
                    let c = lib.component(component)?;
                    let sym = lib.symbol(&c.symbol.clone()?)?;
                    Some((sym.pins, c.pin_map.clone()))
                })
            }
            _ => None,
        };
        set_symbol_state(row, lib_pins.as_ref());
    }
}

/// The nets of a netlist as (name, nodes), a node being (designator, pad). The pad is the pin mapped through the
/// component's pin map when the netlist has one.
fn node_groups(nl: &crate::netlist::Netlist) -> Vec<(String, BTreeSet<(String, String)>)> {
    let maps: HashMap<&str, &Vec<(String, String)>> = nl.components.iter().map(|c| (c.designator.as_str(), &c.pin_map)).collect();
    nl.nets
        .iter()
        .filter(|n| !n.pins.is_empty())
        .map(|n| {
            let set = n
                .pins
                .iter()
                .map(|p| {
                    let pad = maps
                        .get(p.designator.as_str())
                        .and_then(|m| m.iter().find(|(pin, _)| *pin == p.pin).map(|(_, pad)| pad.clone()))
                        .unwrap_or_else(|| p.pin.clone());
                    (p.designator.clone(), pad)
                })
                .collect();
            (n.name.clone(), set)
        })
        .collect()
}

/// The KiCad nets whose pins are not on the same nets after the swaps (split, or joined with another net), as
/// "net NAME (designators)".
fn connectivity_changes(before: &crate::netlist::Netlist, after: &crate::netlist::Netlist) -> Vec<String> {
    let b = node_groups(before);
    let a = node_groups(after);
    let a_of: HashMap<&(String, String), usize> = a.iter().enumerate().flat_map(|(j, (_, set))| set.iter().map(move |n| (n, j))).collect();
    let b_of: HashMap<&(String, String), usize> = b.iter().enumerate().flat_map(|(i, (_, set))| set.iter().map(move |n| (n, i))).collect();
    let mut changed: BTreeSet<usize> = BTreeSet::new();
    for (i, (_, set)) in b.iter().enumerate() {
        let groups: BTreeSet<Option<usize>> = set.iter().map(|n| a_of.get(n).copied()).collect();
        let whole = groups.len() == 1 && groups.iter().flatten().next().is_some_and(|&j| a[j].1 == *set);
        if !whole {
            changed.insert(i);
        }
    }
    for (_, set) in a.iter() {
        let groups: BTreeSet<Option<usize>> = set.iter().map(|n| b_of.get(n).copied()).collect();
        if groups.len() > 1 {
            changed.extend(groups.into_iter().flatten());
        }
    }
    changed
        .into_iter()
        .map(|i| {
            let (name, set) = &b[i];
            let des: BTreeSet<&str> = set.iter().map(|(d, _)| d.as_str()).collect();
            format!("net {name} ({})", des.into_iter().collect::<Vec<_>>().join(", "))
        })
        .collect()
}

fn upsert_def<T>(list: &mut Vec<T>, item: T, key: impl Fn(&T) -> &String) {
    match list.iter().position(|d| key(d) == key(&item)) {
        Some(i) => list[i] = item,
        None => list.push(item),
    }
}

/// Symbol-level pin check: a pin that is missing or sits elsewhere in the library symbol.
fn pins_moved(kicad: &[PinDef], lib: &[PinDef]) -> bool {
    if kicad.len() != lib.len() {
        return true;
    }
    lib.iter().any(|lp| match kicad.iter().find(|kp| kp.number == lp.number) {
        Some(kp) => (kp.pos[0] - lp.pos[0]).abs() > 0.01 || (kp.pos[1] - lp.pos[1]).abs() > 0.01,
        None => true,
    })
}

/// KiCad writes a mirrored placed symbol as "lib_id (mirror x)" (flip about the x axis, the y coordinates change:
/// PCBCraft `mirror_y`) or "(mirror y)" (`mirror_x`). Returns (mirror_x, mirror_y) to set on the part.
fn mirror_flags(symbol: &str) -> (bool, bool) {
    (symbol.ends_with("(mirror y)"), symbol.ends_with("(mirror x)"))
}

/// The `lib_id` of a sheet symbol name, without the mirror suffix.
fn base_id(symbol: &str) -> String {
    symbol.split(" (mirror").next().unwrap_or(symbol).to_string()
}

/// The part of a lib_id after ':' (the KiCad item name).
fn item_name(lib_id: &str) -> &str {
    lib_id.rsplit_once(':').map_or(lib_id, |(_, n)| n)
}

/// The KiCad library nickname of a lib_id ("myResistor" of "myResistor:R_10k").
fn nickname(lib_id: &str) -> &str {
    lib_id.split_once(':').map_or("", |(n, _)| n)
}

/// The "Category" of a component created from a KiCad library: the nickname without a leading "my".
fn category_of(lib_id: &str) -> String {
    let nick = nickname(lib_id);
    nick.strip_prefix("my").filter(|s| !s.is_empty()).unwrap_or(nick).to_string()
}

/// Name tokens, lower case, split on `_`, `-` and space.
fn tokens(s: &str) -> BTreeSet<String> {
    s.to_lowercase().split(['_', '-', ' ']).filter(|t| !t.is_empty()).map(str::to_string).collect()
}

fn pin_numbers(sym: Option<&SymbolDef>) -> BTreeSet<String> {
    sym.map(|s| s.pins.iter().map(|p| p.number.clone()).collect()).unwrap_or_default()
}

fn pad_numbers(fp: Option<&FootprintDef>) -> BTreeSet<String> {
    fp.map(|f| f.pads.iter().map(|p| p.number.clone()).collect()).unwrap_or_default()
}

/// Designator order: by letters, then by the trailing number (R2 before R10).
fn des_key(s: &str) -> (String, u64, String) {
    let digits = s.bytes().rev().take_while(|b| b.is_ascii_digit()).count();
    let split = s.len() - digits;
    (s[..split].to_string(), s[split..].parse::<u64>().unwrap_or(0), s.to_string())
}

/// The power ports that can stand for a power symbol `lib_id` of `net`, best first. A port whose name is
/// the net scores 100. A port that only names the net in its `default_value` (the built-in "Ground Port"
/// gives GND) scores by the KiCad symbol name, see `default_net_score`. The same names in another case: 90.
fn power_candidates(net: &str, lib_id: &str, ports: &[SymbolDef]) -> Vec<Candidate> {
    let mut candidates: Vec<Candidate> = ports
        .iter()
        .filter_map(|d| {
            let port_net = if d.default_value.is_empty() {
                d.name.as_str()
            } else {
                d.default_value.as_str()
            };
            if d.name == net {
                Some(Candidate {
                    name: d.name.clone(),
                    library: String::new(),
                    score: 100,
                    reason: "same net name".into(),
                })
            } else if port_net == net {
                let score = default_net_score(item_name(lib_id), &d.name);
                Some(Candidate {
                    name: d.name.clone(),
                    library: String::new(),
                    score,
                    reason: "same net name (default value)".into(),
                })
            } else if d.name.eq_ignore_ascii_case(net) || port_net.eq_ignore_ascii_case(net) {
                Some(Candidate {
                    name: d.name.clone(),
                    library: String::new(),
                    score: 90,
                    reason: "same net name, other case".into(),
                })
            } else {
                None
            }
        })
        .collect();
    sort_candidates(&mut candidates);
    candidates
}

/// Score of a port whose `default_value` alone gives the net, by the KiCad symbol name `symbol`:
/// "earth" or "chassis" prefers the port named Earth or Chassis; "gndref" or "signal" prefers Signal;
/// other names (GND, GNDD, GNDPWR) prefer "Ground Port", or any port with none of Earth, Signal, Chassis.
/// The preferred port gets 100, the others 95.
fn default_net_score(symbol: &str, port: &str) -> u8 {
    let sym = symbol.to_lowercase();
    let name = port.to_lowercase();
    let preferred = if sym.contains("earth") {
        name.contains("earth")
    } else if sym.contains("chassis") {
        name.contains("chassis")
    } else if sym.contains("gndref") || sym.contains("signal") {
        name.contains("signal")
    } else {
        name.contains("ground port") || !["earth", "signal", "chassis"].iter().any(|w| name.contains(w))
    };
    if preferred {
        100
    } else {
        95
    }
}

/// Merges repeated warnings, keeping the order of first appearance. A message that appears N > 1 times
/// is written once as "<msg> (x N)".
fn dedup_warnings(warnings: Vec<String>) -> Vec<String> {
    let mut order: Vec<(String, usize)> = vec![];
    let mut index: HashMap<String, usize> = HashMap::new();
    for w in warnings {
        match index.get(&w) {
            Some(&i) => order[i].1 += 1,
            None => {
                index.insert(w.clone(), order.len());
                order.push((w, 1));
            }
        }
    }
    order.into_iter().map(|(w, n)| if n > 1 { format!("{w} (x {n})") } else { w }).collect()
}

fn sort_candidates(c: &mut Vec<Candidate>) {
    c.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
    c.truncate(12);
}

/// The candidates of a KiCad component among the prepared library components, best first (at most 12).
fn rank(prep: &[Prep], ksym: &SymbolDef, kfp: Option<&FootprintDef>, kname: &str) -> Vec<Candidate> {
    let kt = tokens(kname);
    let kl = kname.to_lowercase();
    let mut out = vec![];
    for p in prep {
        let ct = tokens(&p.comp.name);
        let cl = p.comp.name.to_lowercase();
        let by_name = !kt.is_disjoint(&ct) || (!kl.is_empty() && !cl.is_empty() && (cl.contains(&kl) || kl.contains(&cl)));
        let by_prefix = !ksym.prefix.is_empty() && p.sym.as_ref().is_some_and(|s| s.prefix.eq_ignore_ascii_case(&ksym.prefix));
        if !by_name && !by_prefix {
            continue;
        }
        let (score, reason) = score_component(ksym, kfp, &p.comp.name, kname, p.sym.as_ref(), p.fp.as_ref());
        if score > 0 {
            out.push(Candidate {
                name: p.comp.name.clone(),
                library: p.library.clone(),
                score,
                reason,
            });
        }
    }
    sort_candidates(&mut out);
    out
}

/// (board footprint lib_id) of each board footprint, keyed by its `sch_uid` (the hash of the symbol uuid that
/// is the last element of its `(path ...)`). Read from the `.kicad_pcb` next to the project; empty without one.
fn board_fp_ids(dir: &Path, name: &str) -> HashMap<u64, String> {
    let Ok(text) = std::fs::read_to_string(dir.join(format!("{name}.kicad_pcb"))) else {
        return HashMap::new();
    };
    let Ok(root) = sexpr::parse(&text) else { return HashMap::new() };
    root.children("footprint")
        .filter_map(|fp| {
            let lib = fp.arg(0)?;
            let path = fp.value("path")?.rsplit('/').find(|s| !s.is_empty())?;
            Some((uuid_hash(path), lib.to_string()))
        })
        .collect()
}

/// The KiCad parts of the project grouped by (lib_id, board footprint lib_id), and the power symbols by lib_id.
fn collect(project: &Project, fp_ids: &HashMap<u64, String>) -> (BTreeMap<(String, String), GroupRef>, BTreeMap<String, PowerRef>) {
    let mut groups: BTreeMap<(String, String), GroupRef> = BTreeMap::new();
    let mut powers: BTreeMap<String, PowerRef> = BTreeMap::new();
    // Pass 1: the power symbols by lib_id: flagged by KiCad (value false) or detected (value true). A flagged
    // symbol wins over a detected one.
    let mut power_ids: BTreeMap<String, bool> = BTreeMap::new();
    for doc in &project.docs {
        let DocKind::Sheet(sheet) = &doc.kind else { continue };
        for p in &sheet.parts {
            let lib_id = base_id(&p.symbol);
            let Some(sym) = sheet.symbols.get(&lib_id).or_else(|| sheet.symbols.get(&p.symbol)) else {
                continue;
            };
            if sym.power.is_some() {
                power_ids.insert(lib_id, false);
            } else if detected_power(&lib_id, sym, &p.value, fp_ids.contains_key(&p.uid)) {
                power_ids.entry(lib_id).or_insert(true);
            }
        }
    }
    // Pass 2: the parts of power symbols go to `powers`, the others to `groups`.
    for doc in &project.docs {
        let DocKind::Sheet(sheet) = &doc.kind else { continue };
        for p in &sheet.parts {
            let lib_id = base_id(&p.symbol);
            let Some(sym) = sheet.symbols.get(&lib_id).or_else(|| sheet.symbols.get(&p.symbol)) else {
                continue;
            };
            if let Some(&detected) = power_ids.get(&lib_id) {
                let e = powers.entry(lib_id).or_insert_with(|| PowerRef {
                    sym: sym.clone(),
                    count: 0,
                    value: p.value.clone(),
                    detected,
                    uids: vec![],
                });
                e.count += 1;
                e.uids.push(p.uid);
                continue;
            }
            let fp_lib = fp_ids.get(&p.uid).cloned().unwrap_or_default();
            let g = groups.entry((lib_id, fp_lib)).or_insert_with(|| GroupRef {
                sym: sym.clone(),
                fp_key: None,
                fp: None,
                designators: vec![],
                value: p.value.clone(),
                uids: vec![],
            });
            g.designators.push(p.designator.clone());
            g.uids.push(p.uid);
        }
    }
    if let Some(pcb) = project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Pcb(p) => Some(p),
        _ => None,
    }) {
        let uid_group: HashMap<u64, (String, String)> = groups.iter().flat_map(|(k, g)| g.uids.iter().map(move |u| (*u, k.clone()))).collect();
        for f in &pcb.footprints {
            if let Some(g) = uid_group.get(&f.sch_uid).and_then(|k| groups.get_mut(k)) {
                if g.fp_key.is_none() {
                    g.fp_key = Some(f.footprint.clone());
                    g.fp = pcb.fp_defs.get(&f.footprint).cloned();
                }
            }
        }
    }
    (groups, powers)
}

/// Title block fields of a `.kicad_sch` file: title, date, rev, company and "comment N".
fn title_block(file: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(file) else { return vec![] };
    let Ok(root) = sexpr::parse(&text) else { return vec![] };
    let Some(tb) = root.child("title_block") else { return vec![] };
    let mut out: Vec<(String, String)> = ["title", "date", "rev", "company"]
        .iter()
        .map(|k| (k.to_string(), tb.value(k).unwrap_or("").to_string()))
        .collect();
    for c in tb.children("comment") {
        if let (Some(n), Some(t)) = (c.arg(0), c.arg(1)) {
            out.push((format!("comment {n}"), t.to_string()));
        }
    }
    out
}

/// The first string under `key` in the JSON, at any depth.
fn find_string(v: &Value, key: &str) -> Option<String> {
    match v {
        Value::Object(m) => m
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| m.values().find_map(|x| find_string(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_string(x, key)),
        _ => None,
    }
}

fn stack_summary(st: &Stackup) -> Vec<String> {
    st.layers
        .iter()
        .map(|l| {
            let mm = l.thickness.mm64();
            if l.kind == StackKind::Dielectric {
                let name = if l.material.is_empty() {
                    l.name.clone()
                } else {
                    format!("{} {}", l.name, l.material)
                };
                format!("{name} {mm:.4} mm Dk {}", l.dk)
            } else {
                format!("{} {mm:.4} mm", l.name)
            }
        })
        .collect()
}

/// The stack-up of the first board of the project.
fn board_stack(project: &Project) -> Option<Stackup> {
    project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Pcb(p) => Some(p.stackup.clone()),
        _ => None,
    })
}

/// Puts `st` on the board and in its stack-up documents.
fn set_board_stack(project: &mut Project, st: &Stackup) {
    for doc in project.docs.iter_mut() {
        match &mut doc.kind {
            DocKind::Pcb(p) => p.stackup = st.clone(),
            DocKind::Stackup(s) => **s = st.clone(),
            _ => {}
        }
    }
}

/// Copper rows and drill pairs written on the library stack-up's copper layers move to the board's copper layers
/// at the same position.
fn remap_layers(st: &mut Stackup, lib_copper: &[Layer], kicad_copper: &[Layer]) {
    let map = |l: Layer| -> Layer { lib_copper.iter().position(|x| *x == l).map_or(l, |i| kicad_copper[i]) };
    for row in st.layers.iter_mut().filter(|r| r.kind == StackKind::Copper) {
        row.layer = row.layer.map(map);
    }
    for pair in st.drill_pairs.iter_mut() {
        pair.from = map(pair.from);
        pair.to = map(pair.to);
    }
}

/// Title block fields onto the root sheet: title, company, revision, date and comments (sheet parameters).
fn apply_title(sheet: &mut Sheet, fields: &[(String, String)]) {
    for (key, value) in fields {
        let param = match key.as_str() {
            "title" => {
                sheet.title = value.clone();
                continue;
            }
            "company" => "CompanyName".to_string(),
            "rev" => "Revision".to_string(),
            "date" => "Date".to_string(),
            other => match other.strip_prefix("comment ") {
                Some(n) => format!("Comment{n}"),
                None => continue,
            },
        };
        if value.is_empty() {
            sheet.params.remove(&param);
        } else {
            sheet.params.insert(param, value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interop::kicad::{fp, pcb, project as kproject, sch};
    use crate::model::{FpTextKind, Layer, NetId, Part, Pcb, Wire};
    use crate::power_ports;
    /// A small KiCad project: R1 (on the board), R2 (no board footprint), GND (flagged power), VBAT (a power_in pin
    /// that KiCad does not flag), one footprint on the board whose symbol is not in the schematic, and a text with
    /// KiCad variables.
    const SCH: &str = r##"(kicad_sch (version 20231120) (generator "eeschema")
  (uuid "11111111-0000-0000-0000-000000000001")
  (paper "A4")
  (title_block (title "Demo") (rev "B") (company "Acme") (date "2026-01-01") (comment 1 "first note"))
  (lib_symbols
    (symbol "Device:R" (pin_numbers hide) (pin_names (offset 0))
      (property "Reference" "R" (at 0 0 0))
      (property "Value" "R" (at 0 0 0))
      (symbol "R_1_1"
        (pin passive line (at 0 3.81 270) (length 1.27)
          (name "~" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27)))))
        (pin passive line (at 0 -3.81 90) (length 1.27)
          (name "~" (effects (font (size 1.27 1.27))))
          (number "2" (effects (font (size 1.27 1.27)))))))
    (symbol "power:GND" (power) (pin_names (offset 0))
      (property "Reference" "#PWR" (at 0 0 0))
      (property "Value" "GND" (at 0 0 0))
      (symbol "GND_1_1"
        (pin power_in line (at 0 0 90) (length 0)
          (name "GND" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27)))))))
    (symbol "Misc:VBAT" (pin_names (offset 0))
      (property "Reference" "BT" (at 0 0 0))
      (property "Value" "VBAT" (at 0 0 0))
      (symbol "VBAT_1_1"
        (pin power_in line (at 0 0 90) (length 0)
          (name "VBAT" (effects (font (size 1.27 1.27))))
          (number "1" (effects (font (size 1.27 1.27))))))))
  (symbol (lib_id "Device:R") (at 50.8 50.8 0) (unit 1)
    (uuid "aaaa-1")
    (property "Reference" "R1" (at 52 50 0))
    (property "Value" "10k" (at 52 52 0))
    (property "Footprint" "Resistor_SMD:R_0603_1608Metric" (at 50.8 50.8 0))
    (instances (project "Demo" (path "/11111111-0000-0000-0000-000000000001" (reference "R1") (unit 1)))))
  (symbol (lib_id "Device:R") (at 76.2 50.8 0) (unit 1)
    (uuid "aaaa-2")
    (property "Reference" "R2" (at 77 50 0))
    (property "Value" "4k7" (at 77 52 0))
    (instances (project "Demo" (path "/11111111-0000-0000-0000-000000000001" (reference "R2") (unit 1)))))
  (symbol (lib_id "power:GND") (at 76.2 43.18 0) (unit 1)
    (uuid "aaaa-3")
    (property "Reference" "#PWR01" (at 76.2 43.18 0))
    (property "Value" "GND" (at 76.2 43.18 0))
    (instances (project "Demo" (path "/11111111-0000-0000-0000-000000000001" (reference "#PWR01") (unit 1)))))
  (symbol (lib_id "Misc:VBAT") (at 90 43.18 0) (unit 1)
    (uuid "aaaa-4")
    (property "Reference" "BT1" (at 90 40 0))
    (property "Value" "VBAT" (at 90 43.18 0))
    (instances (project "Demo" (path "/11111111-0000-0000-0000-000000000001" (reference "BT1") (unit 1)))))
  (text "${TITLE} ${REVISION} ${FOO}" (at 20 20 0) (effects (font (size 1.27 1.27))) (uuid "t-1"))
  (sheet_instances (path "/" (page "1")))
)
"##;

    /// The board: R1's footprint (linked by its path to aaaa-1), an orphan footprint (no symbol), a board text.
    const PCB: &str = r##"(kicad_pcb (version 20240108) (generator "test")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (footprint "Resistor_SMD:R_0603_1608Metric" (layer "F.Cu") (uuid "u1") (at 120 65)
    (property "Reference" "R1" (at 0 -1.5) (layer "F.SilkS"))
    (property "Value" "10k" (at 0 1.5) (layer "F.Fab"))
    (path "/aaaa-1")
    (fp_text user "Bottom View" (at 0 2) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
    (pad "1" smd roundrect (at -0.8 0) (size 0.9 0.95) (layers "F.Cu") (net 1 "GND") (uuid "p1"))
    (pad "2" smd roundrect (at 0.8 0) (size 0.9 0.95) (layers "F.Cu") (net 2 "VCC") (uuid "p2")))
  (footprint "Misc:Orphan" (layer "F.Cu") (uuid "u9") (at 130 65)
    (property "Reference" "X9" (at 0 0) (layer "F.SilkS"))
    (path "/cccc-9")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 0 "")))
  (gr_text "Rev ${REVISION}" (at 100 100) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
)
"##;

    const PRO: &str = r#"{"meta": {"version": 1}, "text_variables": {"Owner": "me"}}"#;

    const FP_TEXT: &str = r##"(footprint "Misc:Tag" (layer "F.Cu") (uuid "x")
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu"))
  (fp_text user "Bottom View" (at 0 2 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
  (fp_text user "${REFERENCE}" (at 0 -2) (layer "F.SilkS") (effects (font (size 1 1)))))"##;

    fn case(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-kicadimport-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// Writes the KiCad project `demo` into `dir`; returns the .kicad_pro path.
    fn write_project(dir: &Path) -> PathBuf {
        std::fs::write(dir.join("demo.kicad_pro"), PRO).unwrap();
        std::fs::write(dir.join("demo.kicad_sch"), SCH).unwrap();
        std::fs::write(dir.join("demo.kicad_pcb"), PCB).unwrap();
        dir.join("demo.kicad_pro")
    }

    fn comp(name: &str, symbol: &str, footprint: &str) -> LibComponent {
        LibComponent {
            name: name.into(),
            description: String::new(),
            symbol: Some(symbol.into()),
            footprints: vec![footprint.into()],
            pin_map: vec![],
            value: String::new(),
            params: vec![("Category".into(), "Resistor".into())],
            net_tie: false,
            pin_swap: vec![],
            gate_swap: false,
            component_type: String::new(),
            pin_maps: vec![],
            links: vec![],
            alt_symbols: vec![],
            buy_links: vec![],
            symbol_alt: 0,
        }
    }

    /// The KiCad resistor symbol and board footprint of the fixtures.
    fn kicad_r() -> (SymbolDef, FootprintDef) {
        let sym = sch::read(SCH, "demo.kicad_sch").unwrap().value.0.symbols["Device:R"].clone();
        let fp = pcb::read(PCB).unwrap().value.fp_defs["R_0603_1608Metric"].clone();
        (sym, fp)
    }

    /// Library "Lib" under `root`: "R" (the KiCad resistor, exact) and "R_other" (one pin only).
    fn make_library(root: &Path) {
        let (sym, fp) = kicad_r();
        let mut r = sym.clone();
        r.name = "R".into();
        let mut other = sym.clone();
        other.name = "R_other".into();
        other.pins.truncate(1);
        let mut lib = Library {
            dir: root.join("Lib"),
            items: vec![comp("R", "R", "R_0603_1608Metric"), comp("R_other", "R_other", "R_0603_1608Metric")],
            symbols: vec![r, other],
            footprints: vec![fp],
            mem_types: None,
            persist: true,
            last_error: None,
        };
        lib.save().expect("library saved");
    }

    fn row<'a>(plan: &'a ImportPlan, des: &str) -> &'a CompRow {
        plan.components
            .iter()
            .find(|c| c.designators.iter().any(|d| d == des))
            .unwrap_or_else(|| panic!("no row for {des}"))
    }

    fn sheet_of(p: &Project) -> &Sheet {
        p.docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Sheet(s) => Some(&**s),
                _ => None,
            })
            .expect("a sheet")
    }

    fn board_of(p: &Project) -> &Pcb {
        p.docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Pcb(b) => Some(&**b),
                _ => None,
            })
            .expect("a board")
    }

    #[test]
    fn score_component_exact_is_100_and_differing_pins_lower() {
        let (sym, fp) = kicad_r();
        let (s, why) = score_component(&sym, Some(&fp), "R", "R", Some(&sym), Some(&fp));
        assert_eq!(s, 100, "{why}");
        let mut short = sym.clone();
        short.pins.truncate(1);
        let (s2, why2) = score_component(&sym, Some(&fp), "R", "R", Some(&short), Some(&fp));
        assert!(s2 > 0 && s2 < 100, "score {s2}");
        assert!(why2.contains("pins differ: 2 vs 1"), "{why2}");
    }

    #[test]
    fn score_stackup_copper_and_thickness() {
        let four = Stackup::with_copper_layers(4);
        let six = Stackup::with_copper_layers(6);
        let (s, why) = score_stackup(&four, &six);
        assert_eq!(s, 0);
        assert_eq!(why, "copper layers differ: 4 vs 6");
        let (s, why) = score_stackup(&four, &four.clone());
        assert_eq!(s, 100, "{why}");
        assert!(why.contains("dielectrics match"), "{why}");
    }

    #[test]
    fn analyze_ranks_library_items_and_detects_power() {
        let dir = case("analyze");
        let pro = write_project(&dir);
        let root = dir.join("libs");
        make_library(&root);
        let libs = LibContext {
            root,
            active: "Lib".into(),
            persist: false,
        };
        let plan = analyze(&pro, &libs).unwrap();
        assert_eq!(plan.name, "demo");

        // R1 has a board footprint and matches the library "R" exactly.
        let r1 = row(&plan, "R1");
        assert_eq!(r1.footprint, "Resistor_SMD:R_0603_1608Metric");
        assert_eq!(r1.candidates[0].score, 100);
        assert_eq!(
            r1.choice,
            CompChoice::UseLibrary {
                library: "Lib".into(),
                component: "R".into()
            }
        );
        // R2 has no board footprint: still a component, with an empty footprint name.
        let r2 = row(&plan, "R2");
        assert!(r2.footprint.is_empty());
        assert_eq!(r2.pads, 0);

        // GND is flagged power in KiCad and matches the built-in port; VBAT is detected by its power_in pin.
        let gnd = plan.powers.iter().find(|p| p.lib_id == "power:GND").expect("GND row");
        assert!(!gnd.detected);
        assert!(matches!(gnd.choice, PowerChoice::UsePort { .. }), "{:?}", gnd.choice);
        let vbat = plan.powers.iter().find(|p| p.lib_id == "Misc:VBAT").expect("VBAT row");
        assert!(vbat.detected);
        assert_eq!(vbat.net, "VBAT");
        assert!(matches!(vbat.choice, PowerChoice::CreateNew { .. }));
        assert!(!plan.components.iter().any(|c| c.lib_id.starts_with("Misc:VBAT")));

        assert_eq!(plan.page.paper, "A4");
        assert!(plan.page.title_block.contains(&("title".to_string(), "Demo".to_string())));
    }

    #[test]
    fn apply_use_library_replaces_symbol_and_footprint_and_keeps_pad_nets() {
        let dir = case("use");
        let pro = write_project(&dir);
        let root = dir.join("libs");
        make_library(&root);
        let libs = LibContext {
            root,
            active: "Lib".into(),
            persist: false,
        };
        let plan = analyze(&pro, &libs).unwrap();
        let mut next = 1000;
        let imp = apply(&plan, &libs, &mut next).unwrap();
        let (project, report) = imp.value;

        let r1 = sheet_of(&project).parts.iter().find(|p| p.designator == "R1").unwrap().clone();
        assert_eq!(r1.symbol, "R");
        assert_eq!(r1.component, "R");
        assert_eq!(r1.footprint, "R_0603_1608Metric");
        assert!(report.replaced.iter().any(|r| r.contains("Lib: R")), "{:?}", report.replaced);
        assert!(report.moved_pins.is_empty());

        let board = board_of(&project);
        let f = board.footprints.iter().find(|f| f.designator == "R1").unwrap();
        assert_eq!(f.footprint, "R_0603_1608Metric");
        assert_eq!(f.component, "R");
        assert!(f.pad_nets.contains(&("1".to_string(), NetId(1))), "{:?}", f.pad_nets);
        assert!(f.pad_nets.contains(&("2".to_string(), NetId(2))));
        // The orphan footprint (no symbol in the schematic) stays as it was.
        assert!(board.footprints.iter().any(|f| f.designator == "X9"));
        // The power port is created, and its part is a power part without a board footprint.
        assert!(sheet_of(&project).symbols.get("VBAT").is_some_and(|s| s.power.is_some()));
        assert!(!board.footprints.iter().any(|f| f.designator == "BT1"));
    }

    #[test]
    fn apply_create_new_adds_component_and_power_port_to_library() {
        let dir = case("create");
        let pro = write_project(&dir);
        let root = dir.join("libs");
        make_library(&root);
        let libs = LibContext {
            root: root.clone(),
            active: "Lib".into(),
            persist: true,
        };
        let mut plan = analyze(&pro, &libs).unwrap();
        let r1 = plan.components.iter_mut().find(|c| c.designators.iter().any(|d| d == "R1")).unwrap();
        r1.choice = CompChoice::CreateNew {
            library: "Lib".into(),
            name: "R_new".into(),
            category: "Resistor".into(),
        };
        let mut next = 1000;
        let (_, report) = apply(&plan, &libs, &mut next).unwrap().value;
        assert!(report.created.contains(&"Lib: R_new".to_string()), "{:?}", report.created);

        let saved = Library::read_files(&root.join("Lib")).unwrap();
        let item = saved.components.iter().find(|c| c.name == "R_new").expect("component saved");
        assert_eq!(item.symbol.as_deref(), Some("R_new"));
        assert_eq!(item.footprints, vec!["R_0603_1608Metric".to_string()]);
        assert!(item.params.contains(&("Category".to_string(), "Resistor".to_string())));
        assert!(item.params.contains(&("KiCad Library".to_string(), "Device".to_string())));
        assert!(saved.symbols.iter().any(|s| s.name == "R_new"));

        // The detected VBAT became a power port of the library (with a power style).
        let ports = power_ports::load(&root.join("Lib")).0;
        assert!(ports.symbols.iter().any(|s| s.name == "VBAT" && s.power.is_some()));
    }

    #[test]
    fn project_texts_and_variables_map_to_parameters() {
        let dir = case("vars");
        let pro = write_project(&dir);
        let imp = kproject::import(&pro, &mut 1).unwrap();
        let p = &imp.value;
        let texts: Vec<String> = sheet_of(p).texts.iter().map(|t| t.text.clone()).collect();
        assert_eq!(texts, vec!["=Title =Revision ${FOO}".to_string()]);
        assert!(imp.warnings.iter().any(|w| w.contains("${FOO}")), "{:?}", imp.warnings);
        assert!(!imp.warnings.iter().any(|w| w.contains("not imported")));
        let params = &p.options.parameters;
        assert_eq!(params.standard_value("CompanyName"), "Acme");
        assert_eq!(params.standard_value("Revision"), "B");
        assert_eq!(params.value("Owner"), Some("me"));
        assert_eq!(params.value("SheetDate"), Some("2026-01-01"));
        assert_eq!(params.value("Comment1"), Some("first note"));
        // The board text keeps its variable as a parameter too.
        assert_eq!(board_of(p).texts[0].text, "Rev =Revision");
    }

    #[test]
    fn footprint_free_texts_are_kept_and_designator_variable_is_mapped() {
        let imp = fp::read(FP_TEXT, "Tag").unwrap();
        let texts = &imp.value.texts;
        assert_eq!(texts.len(), 2, "{:?}", imp.warnings);
        assert_eq!(texts[0].text, "Bottom View");
        assert_eq!(texts[0].layer, Layer::AssemblyTop);
        assert_eq!(texts[0].kind(), FpTextKind::Free);
        assert_eq!(texts[1].text, ".Designator");
        assert_eq!(texts[1].kind(), FpTextKind::Designator);
    }

    #[test]
    fn power_detection_follows_name_pins_and_rails() {
        let (sym, _) = kicad_r();
        assert!(!detected_power("Device:R", &sym, "10k", true));
        assert!(detected_power("Misc:VBAT", &sym, "VBAT", true));
        assert!(detected_power("myPower:Anything", &sym, "X", true));
        assert!(is_rail("+3V3") && is_rail("+5V") && is_rail("GND") && is_rail("-12V"));
        assert!(!is_rail("10k") && !is_rail("SIG"));
    }

    #[test]
    fn repeated_warnings_are_counted_in_first_appearance_order() {
        let w = |s: &str| s.to_string();
        let out = dedup_warnings(vec![
            w("shape: chamfered pad corners dropped"),
            w("b"),
            w("shape: chamfered pad corners dropped"),
            w("shape: chamfered pad corners dropped"),
            w("c"),
        ]);
        assert_eq!(out, vec!["shape: chamfered pad corners dropped (x 3)", "b", "c"]);
    }

    #[test]
    fn default_value_match_follows_the_kicad_symbol_name() {
        // Built-in ports: Earth Port, Ground Port and Signal Ground all have GND as their default value.
        let ports = power_ports::power_symbols(&[]);
        let best = |lib_id: &str| power_candidates("GND", lib_id, &ports)[0].name.clone();
        assert_eq!(best("myPower:GND"), "Ground Port");
        assert_eq!(best("myPower:GNDD"), "Ground Port");
        assert_eq!(best("myPower:EARTH"), "Earth Port");
        assert_eq!(best("myPower:GNDREF"), "Signal Ground");
        let scores = power_candidates("GND", "myPower:GND", &ports);
        assert_eq!(scores.iter().find(|c| c.name == "Earth Port").map(|c| c.score), Some(95));
        // A port whose own name is the net keeps 100 whatever the symbol.
        let exact = power_candidates("Signal Ground", "myPower:GND", &ports);
        assert_eq!((exact[0].name.as_str(), exact[0].score), ("Signal Ground", 100));
    }

    /// A pin of a test symbol: its number and tip.
    fn pin_at(number: &str, pos: [f32; 2]) -> PinDef {
        PinDef {
            number: number.into(),
            name: "~".into(),
            ptype: PinType::Passive,
            pos,
            len: 1.0,
            dir: 0,
            show_number: true,
            show_name: true,
            part: 0,
        }
    }

    #[test]
    fn fit_pins_identical_when_every_pin_is_at_its_place() {
        let kicad = [pin_at("1", [0.0, 30.0]), pin_at("2", [0.0, 35.0]), pin_at("3", [0.0, 40.0])];
        assert_eq!(fit_pins(&kicad, &kicad, &[]), PinFit::Identical);
        // A pin map that renames the pads: the pads still match, so the pins are identical too.
        let lib = [pin_at("A", [0.0, 30.0]), pin_at("B", [0.0, 35.0]), pin_at("C", [0.0, 40.0])];
        let map = [
            ("1".to_string(), "A".to_string()),
            ("2".to_string(), "B".to_string()),
            ("3".to_string(), "C".to_string()),
        ];
        assert_eq!(fit_pins(&kicad, &lib, &map), PinFit::Identical);
    }

    #[test]
    fn fit_pins_finds_a_double_scale_with_offset() {
        // The RP2350B case: the library draws the KiCad symbol at twice the size and moved by (10, 0).
        let kicad = [pin_at("1", [0.0, 30.0]), pin_at("2", [0.0, 35.0]), pin_at("3", [0.0, 40.0])];
        let lib = [pin_at("1", [10.0, 60.0]), pin_at("2", [10.0, 70.0]), pin_at("3", [10.0, 80.0])];
        match fit_pins(&kicad, &lib, &[]) {
            PinFit::Transform {
                scale,
                rot,
                mirror_x,
                mirror_y,
                offset,
            } => {
                assert_eq!(scale, 2.0);
                assert_eq!((rot, mirror_x, mirror_y), (0, false, false));
                assert!((offset[0] - 10.0).abs() < FIT_TOL && offset[1].abs() < FIT_TOL, "{offset:?}");
            }
            other => panic!("expected a transform, got {other:?}"),
        }
    }

    #[test]
    fn fit_pins_different_when_no_uniform_transform_fits() {
        // The generic resistor: pins at +-20 in KiCad and at +-30 in the library (a ratio of 1.5).
        let kicad = [pin_at("1", [0.0, -20.0]), pin_at("2", [0.0, 20.0])];
        let lib = [pin_at("1", [0.0, -30.0]), pin_at("2", [0.0, 30.0])];
        assert_eq!(fit_pins(&kicad, &lib, &[]), PinFit::Different);
        // A pin with no counterpart in the library is also different.
        let lib_missing = [pin_at("1", [0.0, -20.0]), pin_at("9", [0.0, 20.0])];
        assert_eq!(fit_pins(&kicad, &lib_missing, &[]), PinFit::Different);
    }

    #[test]
    fn scaled_sheet_keeps_its_netlist() {
        let dir = case("scaled");
        let pro = wired_project(&dir);
        let libs = LibContext {
            root: dir.join("libs"),
            active: "Lib".into(),
            persist: false,
        };
        let base = project::import(&pro, &mut 1).unwrap().value;
        let before = sheet_of(&base).clone();
        let mut plan = analyze(&pro, &libs).unwrap();
        plan.sheet_scale = 2.0;
        let mut next = 1000;
        let (project, report) = apply(&plan, &libs, &mut next).unwrap().value;
        assert!(report.net_changes.is_empty(), "{:?}", report.net_changes);
        assert!(report.out_of_frame.is_empty(), "{:?}", report.out_of_frame);
        let sheet = sheet_of(&project);
        for des in ["R1", "R2"] {
            let old = before.parts.iter().find(|p| p.designator == des).unwrap();
            let new = sheet.parts.iter().find(|p| p.designator == des).unwrap();
            assert_eq!(new.pos, [old.pos[0] * 2.0, old.pos[1] * 2.0], "{des} moved to twice its place");
        }
        let wires_before: Vec<Vec<[f32; 2]>> = before
            .wires
            .iter()
            .map(|w| w.points.iter().map(|q| [q[0] * 2.0, q[1] * 2.0]).collect())
            .collect();
        let wires_after: Vec<Vec<[f32; 2]>> = sheet.wires.iter().map(|w| w.points.clone()).collect();
        assert_eq!(wires_before, wires_after, "every wire end is twice its place");
        for des in ["R1", "R2"] {
            let part = sheet.parts.iter().find(|p| p.designator == des).unwrap();
            for (_, tip) in pin_table(sheet, part) {
                assert!(
                    sheet.wires.iter().any(|w| w.points.iter().any(|q| same_pt(*q, tip))),
                    "{des} pin {tip:?} has no wire"
                );
            }
        }
    }

    /// A plan with no components, sheets or libraries, for the tests of the issues.
    fn bare_plan() -> ImportPlan {
        ImportPlan {
            pro: PathBuf::new(),
            name: "T".into(),
            libraries: vec![],
            components: vec![],
            powers: vec![],
            page: PageRow {
                paper: "A4".into(),
                drawing_sheet: String::new(),
                title_block: vec![],
                candidates: vec![],
                choice: PageChoice::Builtin,
            },
            stackup: None,
            warnings: vec!["a reading warning".into()],
            sheet_scale: 1.0,
            scale_suggestion: None,
            sheets: vec![],
        }
    }

    /// A library component row with the given fit and symbol mode.
    fn library_row(des: &str, fit: PinFit, symbol: SymbolMode) -> CompRow {
        CompRow {
            lib_id: format!("Lib:{des}"),
            footprint: String::new(),
            designators: vec![des.into()],
            value: String::new(),
            pins: 2,
            pads: 2,
            candidates: vec![],
            choice: CompChoice::UseLibrary {
                library: "Lib".into(),
                component: des.into(),
            },
            symbol,
            pins_differ: symbol == SymbolMode::Kicad,
            kicad_pins: vec![],
            fit,
        }
    }

    #[test]
    fn plan_issues_offer_the_scale_and_the_library_symbols() {
        let mut plan = bare_plan();
        let scaled = PinFit::Transform {
            scale: 2.0,
            rot: 0,
            mirror_x: false,
            mirror_y: false,
            offset: [10.0, 0.0],
        };
        plan.components = vec![
            library_row("A", scaled, SymbolMode::Kicad),
            library_row("B", PinFit::Different, SymbolMode::Kicad),
            library_row("C", PinFit::Identical, SymbolMode::Library),
        ];
        let issues = plan_issues(&plan);
        assert_eq!(issues.len(), 3, "{issues:?}");
        assert_eq!(issues[0].severity, Severity::Info);
        assert_eq!(issues[0].text, "1 library symbol is exactly ×2 the KiCad ones");
        assert_eq!(issues[0].fix, Some(FixAction::ScaleSheets(2.0)));
        assert_eq!(issues[1].severity, Severity::Warning);
        assert_eq!(
            issues[1].text,
            "1 component uses a different library drawing: it keeps the KiCad drawing (linked to the library component)"
        );
        assert_eq!(issues[1].fix, Some(FixAction::UseLibrarySymbols));
        assert_eq!(issues[2].text, "a reading warning");
        assert_eq!(issues[2].fix, None);

        // The scale fix sets the factor and moves the rows of that scale to the library symbol; the others stay.
        apply_fix(&mut plan, &FixAction::ScaleSheets(2.0));
        assert_eq!(plan.sheet_scale, 2.0);
        assert_eq!(plan.components[0].symbol, SymbolMode::Library);
        assert_eq!(plan.components[1].symbol, SymbolMode::Kicad);
        let issues = plan_issues(&plan);
        assert_eq!(issues[0].fix, None, "the scale is applied");
        assert!(issues.iter().any(|i| i.fix == Some(FixAction::UseLibrarySymbols)));

        // The library symbols fix switches the rows with differing pins, and the issue goes.
        apply_fix(&mut plan, &FixAction::UseLibrarySymbols);
        assert!(plan.components.iter().all(|r| r.symbol == SymbolMode::Library));
        assert!(!plan_issues(&plan).iter().any(|i| i.fix == Some(FixAction::UseLibrarySymbols)));
    }

    #[test]
    fn plan_issues_warn_when_scaled_sheets_leave_the_frame() {
        let mut plan = bare_plan();
        plan.components = vec![library_row(
            "A",
            PinFit::Transform {
                scale: 2.0,
                rot: 0,
                mirror_x: false,
                mirror_y: false,
                offset: [0.0, 0.0],
            },
            SymbolMode::Kicad,
        )];
        // A4 is 1169 x 827 sheet units: 700 x 500 fits, but twice that does not.
        plan.sheets = vec![
            SheetPreview {
                name: "Small.SchDoc".into(),
                paper: "A4".into(),
                extent: Some(([0.0, 0.0], [300.0, 200.0])),
                ..Default::default()
            },
            SheetPreview {
                name: "Main.SchDoc".into(),
                paper: "A4".into(),
                extent: Some(([0.0, 0.0], [700.0, 500.0])),
                ..Default::default()
            },
        ];
        let issues = plan_issues(&plan);
        let frame = issues.iter().find(|i| i.text.contains("bigger than the A4 frame")).expect("a frame issue");
        assert_eq!(frame.severity, Severity::Info);
        assert_eq!(frame.text, "Scaling ×2 makes the sheets bigger than the A4 frame: Main.SchDoc");
        assert_eq!(frame.fix, None);
    }

    #[test]
    fn plan_issues_for_the_wired_project_after_analysis() {
        let dir = case("issues");
        let pro = wired_project(&dir);
        let root = dir.join("libs");
        make_library_scaled(&root);
        let libs = LibContext {
            root,
            active: "Lib".into(),
            persist: false,
        };
        let mut plan = analyze(&pro, &libs).unwrap();
        use_library_r(&mut plan, &libs);
        // The library resistor is the KiCad one at twice its pins: the scale is suggested and offered.
        assert_eq!(plan.scale_suggestion, Some(2.0));
        assert_eq!(
            row(&plan, "R1").fit,
            PinFit::Transform {
                scale: 2.0,
                rot: 0,
                mirror_x: false,
                mirror_y: false,
                offset: [0.0, 0.0]
            }
        );
        let issues = plan_issues(&plan);
        assert!(issues.iter().any(|i| i.fix == Some(FixAction::ScaleSheets(2.0))), "{issues:?}");
        // Applying the scale fix leaves nothing to change: the sheets are scaled and the netlist kept.
        apply_fix(&mut plan, &FixAction::ScaleSheets(2.0));
        let mut next = 1000;
        let (_, report) = apply(&plan, &libs, &mut next).unwrap().value;
        assert!(report.net_changes.is_empty(), "{:?}", report.net_changes);
    }

    /// Runs the analysis on the real test project (read only; nothing is written).
    /// Library "Lib" with the resistor "R" whose symbol has its pins at twice the KiCad places (pins differ).
    fn make_library_scaled(root: &Path) {
        let (sym, fp) = kicad_r();
        let mut r = sym.clone();
        r.name = "R".into();
        for pin in r.pins.iter_mut() {
            pin.pos = [pin.pos[0] * 2.0, pin.pos[1] * 2.0];
        }
        let mut lib = Library {
            dir: root.join("Lib"),
            items: vec![comp("R", "R", "R_0603_1608Metric")],
            symbols: vec![r],
            footprints: vec![fp],
            mem_types: None,
            persist: true,
            last_error: None,
        };
        lib.save().expect("library saved");
    }

    /// The fixture with two wires, R1 pin 1 to R2 pin 1 and R1 pin 2 to R2 pin 2, ending on the pin tips of the
    /// KiCad symbols (the tips are read by a first import, then written in mm).
    fn wired_project(dir: &Path) -> PathBuf {
        let pro = write_project(dir);
        let base = project::import(&pro, &mut 1).unwrap().value;
        let sheet = sheet_of(&base);
        let tips = |des: &str| -> Vec<[f32; 2]> {
            let p = sheet.parts.iter().find(|p| p.designator == des).expect("part");
            pin_table(sheet, p).into_iter().map(|(_, at)| at).collect()
        };
        let (a, b) = (tips("R1"), tips("R2"));
        let mut wires = String::new();
        for k in 0..2 {
            wires += &format!(
                "  (wire (pts (xy {} {}) (xy {} {})) (stroke (width 0) (type default)) (uuid \"w{k}\"))\n",
                a[k][0] * 0.254,
                a[k][1] * 0.254,
                b[k][0] * 0.254,
                b[k][1] * 0.254
            );
        }
        std::fs::write(dir.join("demo.kicad_sch"), SCH.replace("  (sheet_instances", &(wires + "  (sheet_instances"))).unwrap();
        pro
    }

    /// Sets the rows of R1 and R2 to the library resistor, and recomputes their symbol state.
    fn use_library_r(plan: &mut ImportPlan, libs: &LibContext) {
        for r in plan.components.iter_mut().filter(|c| c.designators.iter().any(|d| d == "R1" || d == "R2")) {
            r.choice = CompChoice::UseLibrary {
                library: "Lib".into(),
                component: "R".into(),
            };
        }
        refresh_symbol_states(&mut plan.components, libs);
    }

    #[test]
    fn kicad_mode_keeps_the_kicad_symbol_and_takes_the_library_component() {
        let dir = case("kicad-mode");
        let pro = wired_project(&dir);
        let root = dir.join("libs");
        make_library_scaled(&root);
        let libs = LibContext {
            root,
            active: "Lib".into(),
            persist: false,
        };
        let mut plan = analyze(&pro, &libs).unwrap();
        use_library_r(&mut plan, &libs);
        let r1 = row(&plan, "R1");
        assert!(r1.pins_differ, "the library pins are at twice the KiCad ones");
        assert_eq!(r1.symbol, SymbolMode::Kicad);

        let base = project::import(&pro, &mut 1).unwrap().value;
        let before = sheet_of(&base).clone();
        let mut next = 1000;
        let (project, report) = apply(&plan, &libs, &mut next).unwrap().value;
        let sheet = sheet_of(&project);
        let part = sheet.parts.iter().find(|p| p.designator == "R1").unwrap();
        let old = before.parts.iter().find(|p| p.designator == "R1").unwrap();
        assert_eq!(part.symbol, old.symbol, "the KiCad symbol stays");
        assert!(
            sheet.symbols.get(&old.symbol).is_some_and(|s| s.pins.len() == 2),
            "the KiCad definition is kept"
        );
        assert_eq!(part.component, "R");
        assert_eq!(part.footprint, "R_0603_1608Metric");
        assert!(!report.moved_pins.contains(&"R1".to_string()), "{:?}", report.moved_pins);
        assert!(report.net_changes.is_empty(), "{:?}", report.net_changes);
        let wires_before: Vec<_> = before.wires.iter().map(|w| w.points.clone()).collect();
        let wires_after: Vec<_> = sheet.wires.iter().map(|w| w.points.clone()).collect();
        assert_eq!(wires_before, wires_after, "the wires are not moved");
    }

    #[test]
    fn library_mode_rewires_moved_pins_and_keeps_connectivity() {
        let dir = case("rewire");
        let pro = wired_project(&dir);
        let root = dir.join("libs");
        make_library_scaled(&root);
        let libs = LibContext {
            root,
            active: "Lib".into(),
            persist: false,
        };
        let mut plan = analyze(&pro, &libs).unwrap();
        use_library_r(&mut plan, &libs);
        for r in plan.components.iter_mut().filter(|c| c.pins_differ) {
            r.symbol = SymbolMode::Library;
        }
        let mut next = 1000;
        let (project, report) = apply(&plan, &libs, &mut next).unwrap().value;

        assert!(report.net_changes.is_empty(), "{:?}", report.net_changes);
        assert!(report.moved_pins.contains(&"R1".to_string()), "{:?}", report.moved_pins);
        let sheet = sheet_of(&project);
        let r1 = sheet.parts.iter().find(|p| p.designator == "R1").unwrap();
        assert_eq!(r1.symbol, "R", "the library symbol is used");
        // Each wire end at R1's new pin tips: the pins are on the wires again.
        let tips: Vec<[f32; 2]> = pin_table(sheet, r1).into_iter().map(|(_, at)| at).collect();
        for t in &tips {
            let on = sheet.wires.iter().any(|w| w.points.iter().any(|q| same_pt(*q, *t)));
            assert!(on, "no wire at the new pin tip {t:?}");
        }
    }

    /// A resistor at (100, 100) with its pins at 80 and 120, wired to the nets of wires A (on pin 1) and B (on pin 2),
    /// and a library symbol with the pins at 60 and 140. `other` is a wire of another net.
    fn swap_case(other: Option<Wire>, boxed: bool) -> (Sheet, Target, Project) {
        let dir = case(if boxed { "swap-boxed" } else { "swap-other" });
        let pro = write_project(&dir);
        let shell = Project {
            docs: vec![],
            ..project::import(&pro, &mut 1).unwrap().value
        };
        let mut sheet = Sheet {
            parts: vec![Part {
                symbol: "Resistor".into(),
                pos: [100.0, 100.0],
                designator: "R1".into(),
                value: "10k".into(),
                ..Default::default()
            }],
            ..Sheet::default()
        };
        sheet.ensure_defs();
        let wire = |a: [f32; 2], b: [f32; 2]| Wire {
            points: vec![a, b],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        };
        sheet.wires.push(wire([80.0, 100.0], [80.0, 140.0]));
        sheet.wires.push(wire([120.0, 100.0], [120.0, 140.0]));
        if let Some(w) = other {
            sheet.wires.push(w);
        }
        if boxed {
            // Junctions on the three free sides of the cell beside the new pin 1 (its exit cell is (55, 100)).
            for at in [[50.0, 100.0], [55.0, 95.0], [55.0, 105.0]] {
                sheet.junctions.push(crate::model::Junction::at(at));
            }
        }
        let mut def = sheet.symbols["Resistor"].clone();
        def.name = "R2x".into();
        for pd in def.pins.iter_mut() {
            pd.pos = [pd.pos[0] * 2.0, pd.pos[1] * 2.0];
        }
        let target = Target {
            symbol: def,
            footprint: None,
            footprint_name: String::new(),
            component: "R".into(),
            pin_map: vec![],
        };
        (sheet, target, shell)
    }

    #[test]
    fn swap_part_falls_back_when_a_pin_lands_on_another_net() {
        // Another net's wire runs through the new tip of pin 1 (60, 100): the swap is undone.
        let other = Wire {
            points: vec![[60.0, 90.0], [60.0, 110.0]],
            net_no: 0,
            locked: false,
            width: Default::default(),
            color: None,
        };
        let (mut sheet, target, shell) = swap_case(Some(other), false);
        let before = sheet.clone();
        let used = Library {
            dir: PathBuf::new(),
            items: vec![],
            symbols: vec![],
            footprints: vec![],
            mem_types: None,
            persist: false,
            last_error: None,
        };
        let out = swap_part(&mut sheet, 0, 1, &target, (false, false), &shell, &used, &mut HashSet::new());
        assert!(out.fell_back, "{out:?}");
        assert_eq!(sheet.parts[0].symbol, "Resistor", "the KiCad drawing stays");
        assert_eq!(sheet.parts[0].component, "R", "the library component is kept");
        assert_eq!(sheet.wires.len(), before.wires.len());
        assert!(sheet.labels.is_empty());
    }

    #[test]
    fn swap_part_joins_a_boxed_in_pin_with_labels() {
        let (mut sheet, target, shell) = swap_case(None, true);
        let used = Library {
            dir: PathBuf::new(),
            items: vec![],
            symbols: vec![],
            footprints: vec![],
            mem_types: None,
            persist: false,
            last_error: None,
        };
        let mut taken = HashSet::new();
        let out = swap_part(&mut sheet, 0, 1, &target, (false, false), &shell, &used, &mut taken);
        assert!(!out.fell_back, "{out:?}");
        assert!(out.labelled, "{out:?}");
        // Pin 1 (boxed in) has a label on each of its tips, with the same name. Pin 2's old tip is on the edge of the
        // new body, so it is labelled too: each labelled pin has a pair.
        let at = |p: [f32; 2]| sheet.labels.iter().find(|l| l.pos == p).map(|l| l.text.clone());
        let (new1, old1) = (
            at([60.0, 100.0]).expect("label on the new tip of pin 1"),
            at([80.0, 100.0]).expect("label on the old tip of pin 1"),
        );
        assert_eq!(new1, old1, "the same name on both tips");
        assert_eq!(new1, "R1_1");
        assert_eq!(sheet.labels.len() % 2, 0);
        assert!(taken.contains("R1_1") && taken.contains(&sheet.labels[sheet.labels.len() - 1].text));
    }
}
