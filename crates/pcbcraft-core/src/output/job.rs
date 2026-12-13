//! Output job runner: runs every enabled `OutputItem` of a project's `OutputJob` with the
//! writers in this module and returns the produced files.

use std::path::{Component, Path};

use crate::library::Library;
use crate::model::paper_mm;
use crate::model::{DocKind, Document, Layer, OutFile, OutputItem, OutputJob, OutputKind, OutputSettings, Pcb, Project, Variant, Zeros, NO_VARIATION};
use crate::netlist;
use crate::output::excellon::DrillStyle;
use crate::output::gerber::{GerberOptions, GerberStyle};
use crate::output::plot::Page;
use crate::output::step::StepOptions;
use crate::output::{bom, drill_doc, excellon, gerber, idf, ipc2581, ipc356, odbpp, pdf, plot, print, step, svg, testpoints};

/// The default job: Gerber, drill, pick-and-place, BOM, schematic PDF, netlist, STEP.
pub fn default_job() -> OutputJob {
    let item = |name: &str, kind: OutputKind, folder: &str| OutputItem {
        name: name.into(),
        enabled: true,
        kind,
        folder: folder.into(),
        variant: String::new(),
        settings: Default::default(),
    };
    OutputJob {
        name: "Outputs".into(),
        zip_sections: vec![],
        items: vec![
            item("Gerber", OutputKind::Gerber, "Gerber"),
            item("NC Drill", OutputKind::Drill, "Gerber"),
            item("Pick and Place", OutputKind::PickAndPlace, "Assembly"),
            item("Bill of Materials", OutputKind::Bom, "BOM"),
            item("Schematic Prints", OutputKind::SchematicPdf, "Documents"),
            item("Netlist", OutputKind::Netlist { format: "pcbcraft".into() }, "Netlist"),
            item("STEP", OutputKind::Step, "3D"),
        ],
    }
}

/// Why an item produced no files: a skip is not an error.
enum Stop {
    Skip(&'static str),
    Fail(String),
}

impl From<String> for Stop {
    fn from(e: String) -> Stop {
        Stop::Fail(e)
    }
}

/// The first PCB of the project: its file prefix (name without extension) and the board.
type Board<'a> = Option<(&'a str, &'a Pcb)>;

/// Name of a file or document without its extension ("DemoBoard.PcbDoc" -> "DemoBoard").
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name)
}

fn board_of<'a>(board: Board<'a>) -> Result<(&'a str, &'a Pcb), Stop> {
    board.ok_or(Stop::Skip("no board"))
}

/// The variant an item uses; None for no variation.
fn item_variant<'a>(project: &'a Project, name: &str) -> Result<Option<&'a Variant>, String> {
    if name.is_empty() || name == NO_VARIATION {
        return Ok(None);
    }
    project
        .variant(name)
        .map(Some)
        .ok_or_else(|| format!("no variant called '{name}' in {}", project.name))
}

fn text_file(name: String, text: String) -> OutFile {
    OutFile {
        name,
        bytes: text.into_bytes(),
    }
}

/// Writes one item. Errors and skips are both `Stop`.
/// The title block source of sheet `doc` in `project` (None = the built-in block).
fn tb_of(project: &Project, doc: u64, name: &str) -> Option<crate::sheet_geom::title_block::TbSource> {
    crate::sheet_geom::title_block::source_in(project, doc, name)
}

/// The Gerber units, format, zeros, X2 and outline layer of the settings (the writer's own when unset).
fn gerber_style(st: &OutputSettings) -> Result<GerberStyle, Stop> {
    let d = GerberStyle::default();
    let outline_layer = match st.outline_layer.trim() {
        "" => None,
        n => Some(Layer::from_name(n).ok_or_else(|| Stop::Fail(format!("no layer called '{n}'")))?),
    };
    Ok(GerberStyle {
        inch: st.inch,
        int_digits: st.format.map_or(d.int_digits, |f| f.0),
        frac_digits: st.format.map_or(d.frac_digits, |f| f.1),
        trailing_zeros: st.zeros == Some(Zeros::Trailing),
        x2: !st.no_x2,
        outline_layer,
    })
}

/// The layers named by their `Layer::name` (empty = none named: the writer's default).
fn layers_named(names: &[String]) -> Result<Vec<Layer>, Stop> {
    names
        .iter()
        .map(|n| Layer::from_name(n).ok_or_else(|| Stop::Fail(format!("no layer called '{n}'"))))
        .collect()
}

/// The sheets of the settings: all of them when none is named (by document name or its stem).
fn sheet_chosen(st: &OutputSettings, name: &str) -> bool {
    st.sheets.is_empty() || st.sheets.iter().any(|s| s == name || s == stem(name))
}

/// The pages a PDF output prints before its page selection, by document name: one page per schematic
/// sheet (`SchematicPdf`), or the board with the layers of the kind (`BoardPdf`). Other kinds have none.
/// The Output Job view draws these as the thumbnails of the page selection.
pub fn pdf_pages(project: &Project, kind: &OutputKind) -> Vec<(String, Page)> {
    match kind {
        OutputKind::SchematicPdf => project
            .docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Sheet(s) => Some((
                    d.name.clone(),
                    plot::plot_sheet_tb(
                        &crate::project::params::plot_sheet(project, d, s),
                        stem(&d.name),
                        tb_of(project, d.id, &d.name).as_ref(),
                    ),
                )),
                _ => None,
            })
            .collect(),
        OutputKind::BoardPdf { layers } => {
            let Some(d) = project.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))) else {
                return vec![];
            };
            let DocKind::Pcb(p) = &d.kind else { return vec![] };
            let mut pcb = (**p).clone();
            pcb.param_scope = crate::project::params::scope_for_doc(project, d.id);
            match layers_of(&pcb, layers) {
                Ok(layers) => vec![(d.name.clone(), plot::plot_board(&pcb, &layers, false))],
                Err(_) => vec![],
            }
        }
        _ => vec![],
    }
}

/// The page transforms of a print: black and white or grey, then the paper size, orientation, margin and
/// scale (`fit_to_paper`). Without a paper size each page keeps its own size, as before.
pub fn print_pages(st: &OutputSettings, mut pages: Vec<Page>) -> Vec<Page> {
    for p in &mut pages {
        if st.mono {
            plot::to_mono(p);
        } else if st.grey {
            plot::to_grey(p);
        }
    }
    if st.paper.trim().is_empty() {
        return pages;
    }
    let (w, h) = paper_mm(&st.paper);
    let (long, short) = (w.max(h) as f64, w.min(h) as f64);
    let paper = if st.landscape { [long, short] } else { [short, long] };
    let scale = (st.scale_pct > 0).then(|| st.scale_pct as f64 / 100.0);
    pages
        .iter()
        .map(|p| plot::fit_to_paper(p, paper, st.margin_mm.max(0.0) as f64, scale))
        .collect()
}

/// A PDF that goes to a printer instead of the folder (`OutputSettings::to_printer`), sent by
/// `send_prints` when the job runs.
#[derive(Clone, Debug, PartialEq)]
pub struct PrintJob {
    /// The output that made it.
    pub item: String,
    pub printer: String,
    pub copies: u32,
    /// The file name the PDF has in the temp folder (not in the output folder).
    pub name: String,
    pub pdf: Vec<u8>,
}

/// The PDF of a PDF output: a file in the output folder, or a print job when the output goes to a printer.
fn pdf_out(item: &OutputItem, name: String, bytes: Vec<u8>, prints: &mut Vec<PrintJob>) -> Result<Vec<OutFile>, Stop> {
    let st = &item.settings;
    if !st.to_printer {
        return Ok(vec![OutFile { name, bytes }]);
    }
    if st.printer.trim().is_empty() {
        return Err(Stop::Fail("no printer chosen".into()));
    }
    prints.push(PrintJob {
        item: item.name.clone(),
        printer: st.printer.clone(),
        copies: st.copies.max(1),
        name,
        pdf: bytes,
    });
    Ok(vec![])
}

/// Sends the print jobs of a run to their printers (`lp`). One message per job: sent, or why not.
pub fn send_prints(prints: &[PrintJob]) -> Vec<String> {
    prints
        .iter()
        .map(|j| match print::send(&j.printer, j.copies, &j.name, &j.pdf) {
            Ok(()) => format!(
                "{}: printed on {} ({} cop{})",
                j.item,
                j.printer,
                j.copies,
                if j.copies == 1 { "y" } else { "ies" }
            ),
            Err(e) => format!("{}: print error — {e}", j.item),
        })
        .collect()
}

fn run_item(project: &Project, item: &OutputItem, board: Board, lib: &Library, prints: &mut Vec<PrintJob>) -> Result<Vec<OutFile>, Stop> {
    let variant = item_variant(project, &item.variant)?;
    let project_stem = stem(&project.name);
    let st = &item.settings;
    Ok(match &item.kind {
        OutputKind::Gerber => {
            let (prefix, pcb) = board_of(board)?;
            let mut files = gerber::write(
                pcb,
                &GerberOptions {
                    prefix: prefix.into(),
                    layers: layers_named(&st.layers)?,
                    style: gerber_style(st)?,
                },
            )?;
            let job = gerber::job_file(pcb, prefix, &files);
            files.push(job);
            files
        }
        OutputKind::Drill => {
            let (prefix, pcb) = board_of(board)?;
            let d = DrillStyle::default();
            let style = DrillStyle {
                inch: st.inch,
                decimals: st.format.map_or(d.decimals, |f| f.1),
                trailing_zeros: st.zeros.map_or(d.trailing_zeros, |z| z == Zeros::Trailing),
                merge_npth: st.merge_npth,
            };
            let mut files = excellon::write_with(pcb, prefix, &style)?;
            if !st.no_drill_map {
                files.extend(drill_doc::files(pcb, prefix));
            }
            files
        }
        OutputKind::PickAndPlace => {
            let (prefix, pcb) = board_of(board)?;
            let style = bom::PnpStyle {
                columns: st.columns.clone(),
                separator: st.separator.clone(),
                side: Some(st.side),
                inch: st.inch,
            };
            vec![text_file(
                format!("{prefix}-PnP.csv"),
                bom::pnp_csv_with(pcb, variant, &bom::dnp_designators(project, variant), &style),
            )]
        }
        OutputKind::Bom => {
            let lines = bom::bom_with_lib(project, variant, Some(lib));
            let lines = if st.ungrouped { bom::ungroup(&lines) } else { lines };
            vec![text_file(format!("{project_stem}-BOM.csv"), bom::bom_csv_columns(&lines, &st.bom_columns))]
        }
        OutputKind::SchematicPdf => {
            let pages: Vec<Page> = pdf_pages(project, &item.kind)
                .into_iter()
                .filter(|(n, _)| sheet_chosen(st, n) && !st.pages_off.contains(n))
                .map(|(_, p)| p)
                .collect();
            if pages.is_empty() {
                return Err(Stop::Skip("no schematic"));
            }
            let pages = print_pages(st, pages);
            pdf_out(item, format!("{project_stem}-Schematics.pdf"), pdf::write(&pages, project_stem), prints)?
        }
        OutputKind::BoardPdf { layers } => {
            let (prefix, pcb) = board_of(board)?;
            let board_name = project
                .docs
                .iter()
                .find(|d| matches!(d.kind, DocKind::Pcb(_)))
                .map(|d| d.name.clone())
                .unwrap_or_default();
            if st.pages_off.contains(&board_name) {
                return Err(Stop::Skip("the board page is left out"));
            }
            let layers = layers_of(pcb, layers)?;
            let page = plot::plot_board(pcb, &layers, false);
            let pages = print_pages(st, vec![page]);
            pdf_out(item, format!("{prefix}.pdf"), pdf::write(&pages, prefix), prints)?
        }
        OutputKind::Svg { what } => {
            if what.trim().is_empty() {
                let (prefix, pcb) = board_of(board)?;
                let page = plot::plot_board(pcb, &plot::default_layers(pcb), false);
                vec![text_file(format!("{prefix}.svg"), svg::write(&page))]
            } else if let Some(d) = project
                .docs
                .iter()
                .find(|d| d.name.eq_ignore_ascii_case(what) || stem(&d.name).eq_ignore_ascii_case(what))
            {
                let page = match &d.kind {
                    DocKind::Sheet(s) => plot::plot_sheet_tb(
                        &crate::project::params::plot_sheet(project, d, s),
                        stem(&d.name),
                        tb_of(project, d.id, &d.name).as_ref(),
                    ),
                    DocKind::Pcb(p) => {
                        let p = crate::project::params::scoped_board_in(project, d, p);
                        plot::plot_board(&p, &plot::default_layers(&p), false)
                    }
                    _ => return Err(Stop::Fail(format!("{} is not a schematic or a PCB", d.name))),
                };
                vec![text_file(format!("{}.svg", stem(&d.name)), svg::write(&page))]
            } else if let Some(layer) = Layer::from_name(what) {
                let (prefix, pcb) = board_of(board)?;
                let page = plot::plot_board(pcb, &[layer], false);
                vec![text_file(format!("{prefix}-{}.svg", layer.name().replace(' ', "")), svg::write(&page))]
            } else {
                return Err(Stop::Fail(format!("no document or layer called '{what}'")));
            }
        }
        OutputKind::Netlist { format } => {
            let nl = netlist::extract(project, lib);
            let text = netlist::export::export_for_project(&nl, format, project_stem)?;
            let ext = match format.as_str() {
                "pcbcraft" => "json",
                "csv" => "csv",
                "spice" => "cir",
                _ => "txt",
            };
            vec![text_file(format!("{project_stem}-netlist.{ext}"), text)]
        }
        OutputKind::Drawing { doc } => {
            let Some(d) = project.docs.iter().find(|d| d.id == *doc) else {
                return Err(Stop::Fail(format!("no drawing document with id {doc} in this project")));
            };
            let crate::model::DocKind::Drawing(drawing) = &d.kind else {
                return Err(Stop::Fail(format!("{} is not a drawing document", d.name)));
            };
            // The drawing printer reads the workspace for views of boards; this project alone is enough here.
            let ws = crate::model::Workspace {
                name: String::new(),
                projects: vec![project.clone()],
                next_id: 0,
                format: crate::model::WORKSPACE_FORMAT,
            };
            let bytes = crate::output::drawing::print_pdf(&ws, project, drawing);
            let stem_doc = d.name.rsplit_once('.').map(|(a, _)| a).unwrap_or(&d.name).to_string();
            pdf_out(item, format!("{stem_doc}.pdf"), bytes, prints)?
        }
        OutputKind::Step => {
            let (prefix, pcb) = board_of(board)?;
            let opts = StepOptions {
                components: !st.no_components,
                holes: !st.no_holes,
                ..Default::default()
            };
            let (text, _) = step::write_with(pcb, prefix, &opts);
            if text.is_empty() {
                return Err(Stop::Skip("the STEP writer gave no data"));
            }
            vec![text_file(format!("{prefix}.step"), text)]
        }
        OutputKind::Ipc356 => {
            let (prefix, pcb) = board_of(board)?;
            ipc356::files(pcb, prefix)
        }
        OutputKind::TestPoints => {
            let (prefix, pcb) = board_of(board)?;
            testpoints::files(pcb, prefix)
        }
        OutputKind::Ipc2581 => {
            let (prefix, pcb) = board_of(board)?;
            ipc2581::write(project, pcb, prefix, lib, variant)?
        }
        OutputKind::Idf => {
            let (prefix, pcb) = board_of(board)?;
            let units = if st.inch { idf::IdfUnits::Thou } else { idf::IdfUnits::Mm };
            idf::write(pcb, prefix, units)?
        }
        OutputKind::Odb => {
            let (prefix, pcb) = board_of(board)?;
            odbpp::write(pcb, prefix)?
        }
        OutputKind::Dxf { layers } => {
            let (prefix, pcb) = board_of(board)?;
            vec![text_file(format!("{prefix}.dxf"), crate::output::dxf::write(pcb, layers)?)]
        }
    })
}

/// The layers named in a BoardPdf/Svg item, or the default set when none are named.
fn layers_of(pcb: &Pcb, names: &[String]) -> Result<Vec<Layer>, Stop> {
    if names.is_empty() {
        return Ok(plot::default_layers(pcb));
    }
    names
        .iter()
        .map(|n| Layer::from_name(n).ok_or_else(|| Stop::Fail(format!("no layer called '{n}'"))))
        .collect()
}

/// Name of the output job document that holds the legacy job of a project: "<project>.OutJob".
pub fn legacy_doc_name(project: &Project) -> String {
    format!("{}.OutJob", stem(&project.name))
}

/// The job of the legacy field `Project::output_job`, or the default job when that one is empty.
pub fn legacy_job(project: &Project) -> OutputJob {
    if project.output_job.items.is_empty() {
        default_job()
    } else {
        project.output_job.clone()
    }
}

/// The legacy job as an output job document with id `id` (not added to any project; the caller does
/// that). Nothing is migrated on load: the legacy field keeps working for projects without documents.
pub fn legacy_as_doc(project: &Project, id: u64) -> Document {
    Document {
        id,
        name: legacy_doc_name(project),
        kind: DocKind::OutJob(Box::new(legacy_job(project))),
    }
}

/// The job to run for a project: the OutJob document `doc` when given (an error if it is not one),
/// else the project's first OutJob document, else the legacy job (`legacy_job`).
pub fn job_to_run(project: &Project, doc: Option<u64>) -> Result<OutputJob, String> {
    let job_of = |d: &Document| match &d.kind {
        DocKind::OutJob(j) => Some((**j).clone()),
        _ => None,
    };
    match doc {
        Some(id) => project
            .docs
            .iter()
            .find(|d| d.id == id)
            .and_then(job_of)
            .ok_or_else(|| format!("no output job document with id {id} in {}", project.name)),
        None => Ok(project.docs.iter().find_map(job_of).unwrap_or_else(|| legacy_job(project))),
    }
}

/// Runs the job. Each item's files go under its `folder`. Returns the files and one message per item.
pub fn run(project: &Project, job: &OutputJob, lib: &Library) -> (Vec<OutFile>, Vec<String>) {
    let (files, messages, _) = run_with_prints(project, job, lib);
    (files, messages)
}

/// Runs the job like `run`, and also returns the PDFs that go to printers (sent by `send_prints`). Those
/// PDFs are not among the files.
pub fn run_with_prints(project: &Project, job: &OutputJob, lib: &Library) -> (Vec<OutFile>, Vec<String>, Vec<PrintJob>) {
    let mut prints: Vec<PrintJob> = Vec::new();
    // Panel documents are written as their flattened boards.
    let flat = match crate::board::panel::flatten_project(project) {
        Ok(flat) => flat,
        Err(e) => return (Vec::new(), vec![format!("Panel: error — {e}")], prints),
    };
    let project = flat.as_ref().unwrap_or(project);
    // Each file with the section of the item that made it (for the zips below).
    let mut tagged: Vec<(&'static str, OutFile)> = Vec::new();
    let mut messages = Vec::new();
    // The first board, with the parameter scope of its project for its texts (Gerber, plots).
    let board_doc = project.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_)));
    let board_pcb: Option<crate::model::Pcb> = board_doc.and_then(|d| match &d.kind {
        DocKind::Pcb(p) => {
            let mut p = (**p).clone();
            p.param_scope = crate::project::params::scope_for_doc(project, d.id);
            Some(p)
        }
        _ => None,
    });
    let board: Board = match (board_doc, board_pcb.as_ref()) {
        (Some(d), Some(p)) => Some((stem(&d.name), p)),
        _ => None,
    };
    for item in &job.items {
        if !item.enabled {
            messages.push(format!("{}: skipped — disabled", item.name));
            continue;
        }
        let printed_before = prints.len();
        match run_item(project, item, board, lib, &mut prints) {
            Ok(list) if prints.len() > printed_before && list.is_empty() => {
                messages.push(format!("{}: to printer {}", item.name, prints[printed_before].printer));
            }
            Ok(list) => {
                let n = list.len();
                // The section folder is the first level; an item folder with the section's own name is not repeated.
                let folder = item.folder.trim_matches('/');
                let folder = if folder == item.kind.category() { "" } else { folder };
                let base = file_base(item, stem(&project.name));
                for mut f in list {
                    f.name = rename_file(&f.name, stem(&project.name), &base, n == 1);
                    if !folder.is_empty() {
                        f.name = format!("{folder}/{}", f.name);
                    }
                    tagged.push((item.kind.category(), f));
                }
                messages.push(format!("{}: {n} file{}", item.name, if n == 1 { "" } else { "s" }));
            }
            Err(Stop::Skip(why)) => messages.push(format!("{}: skipped — {why}", item.name)),
            Err(Stop::Fail(e)) => messages.push(format!("{}: error — {e}", item.name)),
        }
    }
    let files = zip_sections(job, stem(&project.name), tagged, &mut messages);
    (files, messages, prints)
}

/// The base of the file names of an output: its name when the user gave one (not the empty name, the
/// project name or the kind's label), else the project name.
pub fn file_base(item: &OutputItem, project_stem: &str) -> String {
    let n = item.name.trim();
    if n.is_empty() || n == project_stem || n == item.kind.label() {
        return project_stem.to_string();
    }
    n.chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ' | '(' | ')' | '+') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// A file of an output with the project name in its name gets `base` in its place; otherwise a single
/// file takes `base` and its extension, and several files get `base-` in front. Folders are kept.
pub fn rename_file(name: &str, project_stem: &str, base: &str, single: bool) -> String {
    if base == project_stem {
        return name.to_string();
    }
    let (folder, file) = match name.rsplit_once('/') {
        Some((f, n)) => (Some(f), n),
        None => (None, name),
    };
    let new_file = if let Some(rest) = file.strip_prefix(project_stem) {
        format!("{base}{rest}")
    } else if single {
        match file.rsplit_once('.') {
            Some((_, ext)) => format!("{base}.{ext}"),
            None => base.to_string(),
        }
    } else {
        format!("{base}-{file}")
    };
    match folder {
        Some(f) => format!("{f}/{new_file}"),
        None => new_file,
    }
}

/// The (name, bytes) entries of one zip.
type ZipEntries = Vec<(String, Vec<u8>)>;

/// Puts every file in its section folder (`Fabrication/`, `Assembly/`, `Documentation/`, `3D/`, ...).
/// A section listed in `job.zip_sections` becomes one zip inside its folder, `<Section>/<project>-<Section>.zip`
/// (the entries keep the item folders); the other files stay loose in the folder.
fn zip_sections(job: &OutputJob, project_stem: &str, tagged: Vec<(&'static str, OutFile)>, messages: &mut Vec<String>) -> Vec<OutFile> {
    let mut out = Vec::new();
    let mut zips: Vec<(String, ZipEntries)> = job.zip_sections.iter().map(|s| (s.clone(), Vec::new())).collect();
    for (cat, f) in tagged {
        match zips.iter_mut().find(|(s, _)| s == cat) {
            Some((_, entries)) => entries.push((f.name, f.bytes)),
            None => out.push(OutFile {
                name: format!("{cat}/{}", f.name),
                bytes: f.bytes,
            }),
        }
    }
    for (section, entries) in zips {
        if entries.is_empty() {
            continue;
        }
        let n = entries.len();
        let name = format!("{section}/{project_stem}-{section}.zip");
        messages.push(format!("{section}: {n} file{} zipped into {name}", if n == 1 { "" } else { "s" }));
        out.push(OutFile {
            name,
            bytes: crate::util::zip::write(&entries),
        });
    }
    out
}

/// Writes the files under `out_dir`, creating the folders. Names must be relative and stay inside
/// `out_dir`; all names are checked before anything is written. Returns the number of files.
pub fn write_files(files: &[OutFile], out_dir: &Path) -> Result<usize, String> {
    for f in files {
        let rel = Path::new(&f.name);
        if rel.is_absolute() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(format!("Unsafe file name '{}'", f.name));
        }
    }
    for f in files {
        let path = out_dir.join(&f.name);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        }
        std::fs::write(&path, &f.bytes).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
    }
    Ok(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_workspace, Document};

    fn demo_project() -> Project {
        demo_workspace().projects.into_iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    fn lib() -> Library {
        // Not persisted: only the built-in components.
        Library::open(std::env::temp_dir().join("pcbcraft-job-tests-unused"), false)
    }

    fn only(kind: OutputKind, folder: &str) -> OutputJob {
        OutputJob {
            name: "t".into(),
            items: vec![OutputItem {
                name: kind.label(),
                enabled: true,
                kind,
                folder: folder.into(),
                variant: String::new(),
                settings: Default::default(),
            }],
            zip_sections: vec![],
        }
    }

    fn item(name: &str, kind: OutputKind, folder: &str, variant: &str) -> OutputItem {
        OutputItem {
            name: name.into(),
            enabled: true,
            kind,
            folder: folder.into(),
            variant: variant.into(),
            settings: Default::default(),
        }
    }

    #[test]
    fn output_names_replace_the_project_name() {
        let gerber = |name: &str| item(name, OutputKind::Gerber, "", "");
        assert_eq!(file_base(&gerber("Gerber"), "DemoBoard"), "DemoBoard", "the label is the default name");
        assert_eq!(file_base(&gerber(" "), "DemoBoard"), "DemoBoard");
        assert_eq!(file_base(&gerber("Fab 2"), "DemoBoard"), "Fab 2");
        assert_eq!(file_base(&gerber("a/b.c"), "DemoBoard"), "a_b_c");
        assert_eq!(rename_file("DemoBoard-Top.GTL", "DemoBoard", "Fab 2", false), "Fab 2-Top.GTL");
        assert_eq!(rename_file("BOM/DemoBoard-BOM.csv", "DemoBoard", "Parts", true), "BOM/Parts-BOM.csv");
        assert_eq!(rename_file("Drawing1.pdf", "DemoBoard", "Sheet", true), "Sheet.pdf");
        assert_eq!(rename_file("Drawing1.pdf", "DemoBoard", "Sheet", false), "Sheet-Drawing1.pdf");
        assert_eq!(
            rename_file("DemoBoard-BOM.csv", "DemoBoard", "DemoBoard", false),
            "DemoBoard-BOM.csv",
            "default names are kept"
        );
    }

    #[test]
    fn a_job_uses_the_name_and_the_variant_of_each_output() {
        let mut project = demo_project();
        let (plain, _) = run(&project, &only(OutputKind::PickAndPlace, ""), &lib());
        let plain_text = text_of(&plain, "Assembly/DemoBoard-PnP.csv").to_string();
        let designator = plain_text.lines().nth(1).unwrap().split(',').next().unwrap().trim_matches('"').to_string();
        project.add_variant("DNP").unwrap();
        project.set_fitted("DNP", &designator, false).unwrap();
        let job = OutputJob {
            name: "t".into(),
            items: vec![
                item("Plain list", OutputKind::PickAndPlace, "", ""),
                item("DNP list", OutputKind::PickAndPlace, "", "DNP"),
            ],
            zip_sections: vec![],
        };
        let (files, messages) = run(&project, &job, &lib());
        assert_eq!(messages.len(), 2, "{messages:?}");
        let plain = text_of(&files, "Assembly/Plain list-PnP.csv");
        let dnp = text_of(&files, "Assembly/DNP list-PnP.csv");
        assert_eq!(dnp.lines().count(), plain.lines().count() - 1, "only the DNP output drops the row");
        assert!(plain.lines().any(|l| l.starts_with(&format!("\"{designator}\""))));
    }

    #[test]
    fn a_section_with_zip_on_is_packed_into_one_file() {
        let project = demo_project();
        let mut job = only(OutputKind::Bom, "BOM");
        job.items.push(item("Pick list", OutputKind::PickAndPlace, "Assembly", ""));
        job.items.push(item("Gerber", OutputKind::Gerber, "Gerber", ""));
        job.zip_sections = vec!["Assembly".into()];
        let (files, messages) = run(&project, &job, &lib());
        let zip = files.iter().find(|f| f.name == "Assembly/DemoBoard-Assembly.zip").expect("the section zip");
        let entries = crate::util::zip::read(&zip.bytes).unwrap();
        assert!(
            entries.len() >= 2,
            "BOM and pick and place: {:?}",
            entries.iter().map(|e| &e.0).collect::<Vec<_>>()
        );
        assert!(entries.iter().any(|e| e.0.starts_with("BOM/")));
        assert!(entries.iter().any(|e| e.0.contains("PnP")));
        assert_eq!(
            files.iter().filter(|f| f.name.starts_with("Assembly/")).count(),
            1,
            "the section folder holds only its zip"
        );
        assert!(
            files.iter().any(|f| f.name.starts_with("Fabrication/Gerber/")),
            "the fabrication files stay in their folder"
        );
        assert!(messages.iter().any(|m| m.contains("zipped")), "{messages:?}");
    }

    fn text_of<'a>(files: &'a [OutFile], name: &str) -> &'a str {
        let f = files
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no file {name}: {:?}", names(files)));
        std::str::from_utf8(&f.bytes).unwrap()
    }

    fn names(files: &[OutFile]) -> Vec<&str> {
        files.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn default_job_has_seven_enabled_items() {
        let job = default_job();
        let names: Vec<&str> = job.items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Gerber",
                "NC Drill",
                "Pick and Place",
                "Bill of Materials",
                "Schematic Prints",
                "Netlist",
                "STEP"
            ]
        );
        assert!(job.items.iter().all(|i| i.enabled));
        assert_eq!(job.items[5].kind, OutputKind::Netlist { format: "pcbcraft".into() });
    }

    #[test]
    fn default_job_runs_on_demo_board() {
        let project = demo_project();
        let (files, messages) = run(&project, &default_job(), &lib());
        let names = names(&files);
        assert!(
            names.iter().filter(|n| n.starts_with("Fabrication/Gerber/") && n.ends_with(".gbr")).count() > 3,
            "{names:?}"
        );
        assert!(
            names
                .iter()
                .any(|n| n.starts_with("Fabrication/Gerber/") && n.contains("PTH") && n.ends_with(".drl")),
            "{names:?}"
        );
        let pnp = text_of(&files, "Assembly/DemoBoard-PnP.csv");
        assert_eq!(pnp.lines().count(), 14, "{pnp}");
        assert!(names.iter().any(|n| n.starts_with("Assembly/BOM/") && n.ends_with(".csv")), "{names:?}");
        let pdf = files.iter().find(|f| f.name.starts_with("Documentation/Documents/")).expect("schematic pdf");
        assert!(pdf.bytes.starts_with(b"%PDF"));
        assert!(names.iter().any(|n| n.starts_with("Netlist/") && n.ends_with(".json")), "{names:?}");
        assert!(messages.iter().any(|m| m.starts_with("Gerber: ")), "{messages:?}");
        assert_eq!(messages.len(), 7, "{messages:?}");
    }

    #[test]
    fn disabled_items_are_skipped() {
        let project = demo_project();
        let mut job = default_job();
        for item in &mut job.items {
            item.enabled = item.name != "Pick and Place";
        }
        let (files, messages) = run(&project, &job, &lib());
        assert!(!files.iter().any(|f| f.name.contains("PnP")));
        assert!(messages.iter().any(|m| m == "Pick and Place: skipped — disabled"), "{messages:?}");
    }

    #[test]
    fn dnp_variant_removes_a_pnp_row() {
        let mut project = demo_project();
        let (plain, _) = run(&project, &only(OutputKind::PickAndPlace, "A"), &lib());
        let plain_text = text_of(&plain, "Assembly/A/DemoBoard-PnP.csv").to_string();
        let designator = plain_text.lines().nth(1).unwrap().split(',').next().unwrap().trim_matches('"').to_string();
        project.add_variant("DNP").unwrap();
        project.set_fitted("DNP", &designator, false).unwrap();
        let mut job = only(OutputKind::PickAndPlace, "");
        job.items[0].variant = "DNP".into();
        let (dnp, messages) = run(&project, &job, &lib());
        let dnp_text = text_of(&dnp, "Assembly/DemoBoard-PnP.csv");
        assert_eq!(dnp_text.lines().count(), plain_text.lines().count() - 1, "{messages:?}");
        assert!(!dnp_text.lines().any(|l| l.starts_with(&format!("\"{designator}\""))));
    }

    #[test]
    fn unknown_variant_is_an_error_message() {
        let project = demo_project();
        let mut job = only(OutputKind::Bom, "");
        job.items[0].variant = "Nope".into();
        let (files, messages) = run(&project, &job, &lib());
        assert!(files.is_empty());
        assert!(messages[0].starts_with("Bill of Materials: error — "), "{messages:?}");
    }

    #[test]
    fn no_board_skips_board_items() {
        let mut project = demo_project();
        project.docs.retain(|d| !matches!(d.kind, DocKind::Pcb(_)));
        let (files, messages) = run(&project, &default_job(), &lib());
        assert!(!files.iter().any(|f| f.name.starts_with("Fabrication/Gerber/") || f.name.starts_with("3D/")));
        assert!(messages.iter().any(|m| m == "STEP: skipped — no board"), "{messages:?}");
    }

    #[test]
    fn write_files_creates_folders_and_refuses_escapes() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-job-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = vec![
            OutFile {
                name: "Gerber/a.gbr".into(),
                bytes: b"G04*".to_vec(),
            },
            OutFile {
                name: "b.csv".into(),
                bytes: b"x".to_vec(),
            },
        ];
        assert_eq!(write_files(&files, &dir), Ok(2));
        assert_eq!(std::fs::read(dir.join("Gerber/a.gbr")).unwrap(), b"G04*");
        assert_eq!(std::fs::read(dir.join("b.csv")).unwrap(), b"x");
        let bad = vec![OutFile {
            name: "../escape.txt".into(),
            bytes: vec![],
        }];
        assert!(write_files(&bad, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Output job documents: a document job runs into a folder; the legacy job is the fallback.
    mod documents {
        use super::*;

        fn demo() -> Project {
            super::demo_project()
        }

        fn lib_for_tests() -> Library {
            Library::open(std::env::temp_dir().join("pcbcraft-job-tests-unused"), false)
        }

        #[test]
        fn legacy_job_becomes_a_document_named_after_the_project() {
            let project = demo();
            let doc = legacy_as_doc(&project, 77);
            assert_eq!(doc.id, 77);
            assert_eq!(doc.name, "DemoBoard.OutJob");
            match &doc.kind {
                DocKind::OutJob(j) => assert_eq!(j.items.len(), 7, "an empty legacy job gives the default job"),
                other => panic!("not an output job: {other:?}"),
            }
        }

        #[test]
        fn projects_without_documents_use_the_legacy_job() {
            let mut project = demo();
            project.docs.retain(|d| !matches!(d.kind, DocKind::OutJob(_)));
            assert_eq!(job_to_run(&project, None).unwrap(), default_job());
            project.output_job = only(OutputKind::Bom, "BOM");
            assert_eq!(job_to_run(&project, None).unwrap(), project.output_job);
        }

        #[test]
        fn a_document_job_is_run_instead_of_the_legacy_job() {
            let mut project = demo();
            project.output_job = only(OutputKind::Bom, "Legacy");
            let mut doc_job = default_job();
            doc_job.items.truncate(1);
            project.docs.push(Document {
                id: 500,
                name: "Fab.OutJob".into(),
                kind: DocKind::OutJob(Box::new(doc_job.clone())),
            });
            assert_eq!(job_to_run(&project, None).unwrap(), doc_job, "the first OutJob document");
            assert_eq!(job_to_run(&project, Some(500)).unwrap(), doc_job);
            assert!(job_to_run(&project, Some(9999)).is_err());
            let sheet_id = project.docs.iter().find(|d| matches!(d.kind, DocKind::Sheet(_))).unwrap().id;
            assert!(job_to_run(&project, Some(sheet_id)).is_err(), "a sheet is not an output job");
        }

        #[test]
        fn a_document_job_runs_into_a_temp_folder() {
            let project = demo();
            let job = only(OutputKind::Bom, "BOM");
            let (files, messages) = run(&project, &job, &lib_for_tests());
            assert_eq!(messages, vec!["Bill of Materials: 1 file".to_string()], "{messages:?}");
            let dir = std::env::temp_dir().join(format!("pcbcraft-e6-doc-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(write_files(&files, &dir), Ok(1));
            let bom = std::fs::read_dir(dir.join("Assembly").join("BOM")).unwrap().count();
            assert_eq!(bom, 1);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn drawing_items_print_the_drawing_document() {
            let mut project = demo();
            let missing = run(&project, &only(OutputKind::Drawing { doc: 999 }, ""), &lib_for_tests());
            assert!(missing.0.is_empty());
            assert!(missing.1[0].contains("no drawing document"), "{:?}", missing.1);
            let board = project
                .docs
                .iter()
                .find(|d| matches!(d.kind, crate::model::DocKind::Pcb(_)))
                .map(|d| d.id)
                .unwrap();
            let drawing = crate::output::drawing::default_drawing(&project, board);
            project.docs.push(crate::model::Document {
                id: 999,
                name: "Demo.DrawDoc".into(),
                kind: crate::model::DocKind::Drawing(Box::new(drawing)),
            });
            let (files, messages) = run(&project, &only(OutputKind::Drawing { doc: 999 }, ""), &lib_for_tests());
            assert_eq!(files.len(), 1, "{messages:?}");
            assert_eq!(files[0].name, "Documentation/Demo.pdf");
            assert!(files[0].bytes.starts_with(b"%PDF"));
        }
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    use crate::model::{demo_workspace, OutputSettings, PnpSide};

    fn demo_project() -> Project {
        demo_workspace().projects.into_iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    fn lib() -> Library {
        Library::open(std::env::temp_dir().join("pcbcraft-job-settings-unused"), false)
    }

    fn with_settings(kind: OutputKind, settings: OutputSettings) -> OutputJob {
        OutputJob {
            name: "t".into(),
            items: vec![OutputItem {
                name: kind.label(),
                enabled: true,
                kind,
                folder: String::new(),
                variant: String::new(),
                settings,
            }],
            zip_sections: vec![],
        }
    }

    fn text_ending(files: &[OutFile], suffix: &str) -> String {
        let f = files.iter().find(|f| f.name.ends_with(suffix)).unwrap_or_else(|| panic!("no {suffix}"));
        String::from_utf8(f.bytes.clone()).unwrap()
    }

    #[test]
    fn a_gerber_in_inches_says_so_in_every_layer_file() {
        let st = OutputSettings {
            inch: true,
            ..Default::default()
        };
        let (files, messages) = run(&demo_project(), &with_settings(OutputKind::Gerber, st), &lib());
        assert!(messages[0].starts_with("Gerber: "), "{messages:?}");
        assert!(text_ending(&files, "TopLayer.gbr").contains("%MOIN*%"));
    }

    #[test]
    fn a_gerber_layer_list_leaves_the_others_out() {
        let st = OutputSettings {
            layers: vec!["Top Layer".into()],
            ..Default::default()
        };
        let (files, _) = run(&demo_project(), &with_settings(OutputKind::Gerber, st), &lib());
        let gbr: Vec<&str> = files.iter().map(|f| f.name.as_str()).filter(|n| n.ends_with(".gbr")).collect();
        assert_eq!(gbr.len(), 2, "{gbr:?}");
        assert!(gbr.iter().any(|n| n.ends_with("TopLayer.gbr")) && gbr.iter().any(|n| n.ends_with("Profile.gbr")));
    }

    #[test]
    fn an_unknown_layer_name_is_an_error_message() {
        let st = OutputSettings {
            layers: vec!["Nope Layer".into()],
            ..Default::default()
        };
        let (files, messages) = run(&demo_project(), &with_settings(OutputKind::Gerber, st), &lib());
        assert!(files.is_empty());
        assert!(messages[0].contains("no layer called 'Nope Layer'"), "{messages:?}");
    }

    #[test]
    fn a_bom_without_the_footprint_column_has_no_footprint() {
        let st = OutputSettings {
            bom_columns: vec!["Designators".into(), "Value".into()],
            ..Default::default()
        };
        let (files, _) = run(&demo_project(), &with_settings(OutputKind::Bom, st), &lib());
        let csv = text_ending(&files, "-BOM.csv");
        assert_eq!(csv.lines().next(), Some("Designators,Value"));
        assert!(!csv.contains("Footprint"));
    }

    #[test]
    fn a_pick_and_place_on_top_has_no_bottom_part() {
        let st = OutputSettings {
            side: PnpSide::Top,
            separator: ";".into(),
            ..Default::default()
        };
        let (files, _) = run(&demo_project(), &with_settings(OutputKind::PickAndPlace, st), &lib());
        let csv = text_ending(&files, "-PnP.csv");
        assert!(!csv.contains("BottomLayer"));
        assert!(csv.lines().next().unwrap().contains(';'), "the separator is used: {csv}");
    }

    #[test]
    fn schematic_prints_take_the_sheets_chosen() {
        let st = OutputSettings {
            sheets: vec!["Nope.SchDoc".into()],
            ..Default::default()
        };
        let (files, messages) = run(&demo_project(), &with_settings(OutputKind::SchematicPdf, st), &lib());
        assert!(files.is_empty());
        assert_eq!(messages, vec!["Schematic PDF: skipped — no schematic".to_string()]);
        let all = run(&demo_project(), &with_settings(OutputKind::SchematicPdf, OutputSettings::default()), &lib());
        assert_eq!(all.0.len(), 1, "every sheet in one PDF");
    }

    #[test]
    fn a_step_without_holes_is_another_file() {
        let (with, _) = run(&demo_project(), &with_settings(OutputKind::Step, OutputSettings::default()), &lib());
        let st = OutputSettings {
            no_holes: true,
            ..Default::default()
        };
        let (without, _) = run(&demo_project(), &with_settings(OutputKind::Step, st), &lib());
        assert_ne!(with[0].bytes, without[0].bytes);
    }

    #[test]
    fn an_output_without_settings_in_an_old_file_is_the_default() {
        let old = r#"{"name":"Gerber","enabled":true,"kind":"Gerber","folder":"Gerber","variant":""}"#;
        let item: OutputItem = serde_json::from_str(old).unwrap();
        assert_eq!(item.settings, OutputSettings::default());
    }
}

#[cfg(test)]
mod per_kind_settings_tests {
    //! Each setting of the Output Job settings pane changes the file the job writes.
    use super::*;
    use crate::model::{demo_workspace, OutputSettings, PnpSide};

    fn demo_project() -> Project {
        demo_workspace().projects.into_iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    fn lib() -> Library {
        Library::open(std::env::temp_dir().join("pcbcraft-job-kinds-unused"), false)
    }

    fn one(kind: OutputKind, settings: OutputSettings) -> OutputJob {
        OutputJob {
            name: "t".into(),
            items: vec![OutputItem {
                name: kind.label(),
                enabled: true,
                kind,
                folder: String::new(),
                variant: String::new(),
                settings,
            }],
            zip_sections: vec![],
        }
    }

    fn bytes_ending(files: &[OutFile], suffix: &str) -> Vec<u8> {
        files
            .iter()
            .find(|f| f.name.ends_with(suffix))
            .unwrap_or_else(|| panic!("no {suffix}: {:?}", files.iter().map(|f| &f.name).collect::<Vec<_>>()))
            .bytes
            .clone()
    }

    fn pages_in(pdf: &[u8]) -> usize {
        String::from_utf8_lossy(pdf).matches("/Type /Page /Parent").count()
    }

    #[test]
    fn a_drill_in_inches_says_so_in_the_header() {
        let st = OutputSettings {
            inch: true,
            ..Default::default()
        };
        let (files, _) = run(&demo_project(), &one(OutputKind::Drill, st), &lib());
        assert!(String::from_utf8_lossy(&bytes_ending(&files, ".drl")).contains("INCH"), "units in the header");
    }

    #[test]
    fn a_pick_and_place_in_inches_names_the_unit_in_its_header() {
        let st = OutputSettings {
            inch: true,
            ..Default::default()
        };
        let (files, _) = run(&demo_project(), &one(OutputKind::PickAndPlace, st), &lib());
        let csv = String::from_utf8(bytes_ending(&files, "-PnP.csv")).unwrap();
        assert!(csv.lines().next().unwrap().contains("(in)"), "{csv}");
        let (plain, _) = run(&demo_project(), &one(OutputKind::PickAndPlace, OutputSettings::default()), &lib());
        let csv = String::from_utf8(bytes_ending(&plain, "-PnP.csv")).unwrap();
        assert!(csv.lines().next().unwrap().contains("(mm)"));
    }

    #[test]
    fn a_pick_and_place_side_leaves_the_other_side_out() {
        let st = OutputSettings {
            side: PnpSide::Bottom,
            ..Default::default()
        };
        let (files, _) = run(&demo_project(), &one(OutputKind::PickAndPlace, st), &lib());
        let csv = String::from_utf8(bytes_ending(&files, "-PnP.csv")).unwrap();
        assert!(!csv.contains(",Top,"), "no top part: {csv}");
    }

    #[test]
    fn a_netlist_format_gives_its_file_extension() {
        for (format, ext) in [("pcbcraft", ".json"), ("csv", ".csv"), ("spice", ".cir")] {
            let kind = OutputKind::Netlist { format: format.into() };
            let (files, messages) = run(&demo_project(), &one(kind, OutputSettings::default()), &lib());
            assert_eq!(files.len(), 1, "{format}: {messages:?}");
            assert!(files[0].name.ends_with(&format!("-netlist{ext}")), "{format}: {}", files[0].name);
        }
    }

    #[test]
    fn a_schematic_pdf_without_a_page_has_one_page_less() {
        // The demo has one sheet: a copy of it makes two.
        let mut project = demo_project();
        let sheet = project.docs.iter().find(|d| matches!(d.kind, DocKind::Sheet(_))).cloned().unwrap();
        project.docs.push(Document {
            id: 9001,
            name: "Second.SchDoc".into(),
            ..sheet
        });
        let (all, _) = run(&project, &one(OutputKind::SchematicPdf, OutputSettings::default()), &lib());
        let all_pages = pages_in(&bytes_ending(&all, "-Schematics.pdf"));
        assert_eq!(all_pages, 2, "two sheets, two pages");
        let st = OutputSettings {
            pages_off: vec!["Second.SchDoc".into()],
            ..Default::default()
        };
        let (files, _) = run(&project, &one(OutputKind::SchematicPdf, st), &lib());
        assert_eq!(pages_in(&bytes_ending(&files, "-Schematics.pdf")), all_pages - 1, "one page left out");
    }

    #[test]
    fn a_pdf_on_a_paper_size_has_that_media_box() {
        let st = OutputSettings {
            paper: "A4".into(),
            ..Default::default()
        };
        let (files, _) = run(&demo_project(), &one(OutputKind::SchematicPdf, st), &lib());
        let pdf = String::from_utf8_lossy(&bytes_ending(&files, "-Schematics.pdf")).to_string();
        assert!(pdf.contains("/MediaBox [0 0 595.28 841.89]"), "A4 portrait");
        let st = OutputSettings {
            paper: "A4".into(),
            landscape: true,
            ..Default::default()
        };
        let (files, _) = run(&demo_project(), &one(OutputKind::SchematicPdf, st), &lib());
        let pdf = String::from_utf8_lossy(&bytes_ending(&files, "-Schematics.pdf")).to_string();
        assert!(pdf.contains("/MediaBox [0 0 841.89 595.28]"), "A4 landscape");
    }

    #[test]
    fn colour_grey_and_black_and_white_are_three_prints() {
        let pdf = |st: OutputSettings| bytes_ending(&run(&demo_project(), &one(OutputKind::SchematicPdf, st), &lib()).0, ".pdf");
        let (c, g, m) = (
            pdf(OutputSettings::default()),
            pdf(OutputSettings {
                grey: true,
                ..Default::default()
            }),
            pdf(OutputSettings {
                mono: true,
                ..Default::default()
            }),
        );
        assert!(c != g && g != m && c != m, "three different prints");
    }

    #[test]
    fn a_printer_output_is_a_print_job_not_a_file() {
        let st = OutputSettings {
            to_printer: true,
            printer: "Office".into(),
            copies: 2,
            ..Default::default()
        };
        let (files, messages, prints) = run_with_prints(&demo_project(), &one(OutputKind::SchematicPdf, st), &lib());
        assert!(files.is_empty(), "{messages:?}");
        assert_eq!(prints.len(), 1);
        assert_eq!(prints[0].printer, "Office");
        assert_eq!(prints[0].copies, 2);
        assert!(prints[0].pdf.starts_with(b"%PDF"));
        assert!(messages.iter().any(|m| m.contains("to printer Office")), "{messages:?}");
    }

    #[test]
    fn a_printer_output_without_a_printer_is_an_error() {
        let st = OutputSettings {
            to_printer: true,
            ..Default::default()
        };
        let (files, messages, prints) = run_with_prints(&demo_project(), &one(OutputKind::SchematicPdf, st), &lib());
        assert!(files.is_empty() && prints.is_empty());
        assert!(messages[0].contains("no printer chosen"), "{messages:?}");
    }

    #[test]
    fn an_idf_in_thou_declares_its_units() {
        let (mm, _) = run(&demo_project(), &one(OutputKind::Idf, OutputSettings::default()), &lib());
        let (thou, _) = run(
            &demo_project(),
            &one(
                OutputKind::Idf,
                OutputSettings {
                    inch: true,
                    ..Default::default()
                },
            ),
            &lib(),
        );
        assert_ne!(mm[0].bytes, thou[0].bytes, "another file");
        assert!(String::from_utf8_lossy(&thou[0].bytes).contains("THOU"), "units in the file");
    }

    #[test]
    fn a_print_scaled_to_half_is_half_the_size() {
        let page = Page {
            size: [200.0, 100.0],
            prims: vec![plot::Prim::Line {
                a: [0.0, 0.0],
                b: [200.0, 100.0],
                width: 1.0,
                color: [0, 0, 0],
            }],
        };
        let st = OutputSettings {
            paper: "A4".into(),
            scale_pct: 50,
            ..Default::default()
        };
        let out = print_pages(&st, vec![page]);
        assert_eq!(out[0].size, [210.0, 297.0], "on an A4 portrait paper");
        let plot::Prim::Line { b, width, .. } = &out[0].prims[0] else {
            panic!("a line")
        };
        assert!((width - 0.5).abs() < 1e-9, "the width halves");
        assert!((b[0] - 155.0).abs() < 1e-6 && (b[1] - 173.5).abs() < 1e-6, "50 % of the page, centred: {b:?}");
    }

    #[test]
    fn fit_to_paper_keeps_the_proportions_inside_the_margins() {
        let page = Page {
            size: [400.0, 200.0],
            prims: vec![plot::Prim::Circle {
                c: [400.0, 200.0],
                r: 1.0,
                width: 0.1,
                color: [0; 3],
                filled: true,
            }],
        };
        let fitted = plot::fit_to_paper(&page, [297.0, 210.0], 10.0, None);
        assert_eq!(fitted.size, [297.0, 210.0]);
        let plot::Prim::Circle { c, r, .. } = fitted.prims[0] else {
            panic!("a circle")
        };
        let s = (297.0 - 20.0) / 400.0;
        assert!((r - s).abs() < 1e-9, "scaled by the fit: {r}");
        assert!((c[0] - 287.0).abs() < 1e-9, "the corner lands at the right margin: {c:?}");
    }
}
