//! Complete projects: a new project that has every standard document, with its board
//! linked to the project's stack-up and rules documents, and completion of an existing project with
//! the documents it lacks (idempotent). The documents are plain data built here; the editors and
//! `sync::sync_project` read them.

use std::collections::HashSet;

use std::path::Path;

use crate::board::stackup_ops::{self, PresetKind};
use crate::model::{
    Assembly, AssemblyItem, AssemblySource, DocKind, Document, LibraryOrigin, OutputItem, OutputJob, OutputKind, Pcb, Project, RuleSet, Sheet, SheetTemplate,
    Stackup, Workspace,
};
use crate::project::library_store::{self as store, StoreKind};
use crate::project::sync::sync_project;
use crate::units::Nm;

/// Extensions of the standard documents of a project, in creation order.
const SCH: &str = "SchDoc";
const PCB: &str = "PcbDoc";
const STACKUP: &str = "StackupDoc";
const RULES: &str = "RulesDoc";
const LIB: &str = "LibDoc";
const VARIANTS: &str = "VariantsDoc";
const OUTJOB: &str = "OutJob";
const DRAW: &str = "DrawDoc";
const ASM: &str = "AsmDoc";
/// The sheet template document (title block), only in projects made with one (`ProjectTemplate::sheet_template`).
const TEMPLATE: &str = "TitleBlockDoc";
const STANDARD_EXTS: [&str; 10] = [SCH, PCB, STACKUP, RULES, LIB, VARIANTS, OUTJOB, DRAW, ASM, TEMPLATE];

/// What a new full project is made of: the board's stack-up, its size and its rules, and the
/// sheet template and stack-up chosen from the general library.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectTemplate {
    /// Copper layers (even, 2..=32 for the presets).
    pub copper_layers: usize,
    /// Total thickness of the board in mm.
    pub thickness_mm: f64,
    /// Through-hole (`Standard`) or laser HDI (`Hdi1N1`, `Hdi2N2`).
    pub hdi: PresetKind,
    pub board_w: Nm,
    pub board_h: Nm,
    /// Rules of the rules document; `None` = the default rule set.
    pub rules: Option<RuleSet>,
    /// The general library's name of `rules` (the document's origin), when it was taken from the library.
    pub rules_item: Option<String>,
    /// Stack-up taken from the general library (item name, stack-up). When set it replaces the
    /// preset built from `copper_layers`, `thickness_mm` and `hdi`.
    pub stackup: Option<(String, Stackup)>,
    /// Sheet template taken from the general library (item name, template): a `SheetTemplate`
    /// document is added and `Project::sheet_template` points to it. `None` = no such document.
    pub sheet_template: Option<(String, SheetTemplate)>,
    /// Output job taken from the general library (the default output job). `None` = the built-in job.
    pub output_job: Option<OutputJob>,
    /// The general library's name of `output_job` (the document's origin), when it was taken from the library.
    pub output_job_item: Option<String>,
    /// Variant configuration to apply to the new project (not a Preferences default any more). `None` = none.
    pub variants: Option<Vec<crate::model::Variant>>,
}

impl Default for ProjectTemplate {
    /// A 2-layer 1.6 mm board of 80 x 60 mm with the default rules and no library items, as boards are today.
    fn default() -> Self {
        ProjectTemplate {
            copper_layers: 2,
            thickness_mm: 1.6,
            hdi: PresetKind::Standard,
            board_w: Nm::from_mm(80.0),
            board_h: Nm::from_mm(60.0),
            rules: None,
            rules_item: None,
            stackup: None,
            sheet_template: None,
            output_job: None,
            output_job_item: None,
            variants: None,
        }
    }
}

/// The stack-up a template describes: the library stack-up when it has one, else the preset.
pub fn template_stackup(opts: &ProjectTemplate) -> Result<Stackup, String> {
    match &opts.stackup {
        Some((_, stack)) => Ok(stack.clone()),
        None => stackup_ops::preset(opts.copper_layers, opts.thickness_mm, opts.hdi),
    }
}

/// Reads sheet template `name` of the general library folder `dir` (`StoreKind::Templates`).
pub fn library_template(dir: &Path, name: &str) -> Result<(String, SheetTemplate), String> {
    let item = store::items(dir, StoreKind::Templates)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("No template called '{name}' in the library"))?;
    let t = serde_json::from_value::<SheetTemplate>(item.data).map_err(|e| format!("Template '{name}' is not valid: {e}"))?;
    Ok((item.name, t))
}

/// Reads stack-up `name` of the general library folder `dir` (`StoreKind::Stackups`).
pub fn library_stackup(dir: &Path, name: &str) -> Result<(String, Stackup), String> {
    let item = store::items(dir, StoreKind::Stackups)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("No stack-up called '{name}' in the library"))?;
    let s = serde_json::from_value::<Stackup>(item.data).map_err(|e| format!("Stack-up '{name}' is not valid: {e}"))?;
    Ok((item.name, s))
}

/// Creates a full project from `opts` the way the New project dialog and the MCP tool do: the name
/// must be non-empty and not used by another project (`.PrjPcb` is added), and the options must
/// pass `check_template`. The project's folder is `folder` ("" = the workspace folder).
pub fn create_project(ws: &mut Workspace, name: &str, folder: &str, opts: &ProjectTemplate) -> Result<usize, String> {
    let full = check_project_name(&project_names(ws), name)?;
    check_template(opts)?;
    let stem = project_stem(&full).to_string();
    let pi = new_full_project(ws, &stem, opts);
    ws.projects[pi].folder = folder.trim().to_string();
    Ok(pi)
}

/// The names of the projects of the workspace, for `check_project_name`.
pub fn project_names(ws: &Workspace) -> Vec<String> {
    ws.projects.iter().map(|p| p.name.clone()).collect()
}

/// The full name (`.PrjPcb` added) of a project called `name` (with or without the extension). Errors when the
/// name is empty or when `existing` already has a project of that name (ignoring case).
pub fn check_project_name(existing: &[String], name: &str) -> Result<String, String> {
    let stem = project_stem(name.trim());
    if stem.is_empty() || stem.eq_ignore_ascii_case(".PrjPcb") {
        return Err("A project needs a name".into());
    }
    let full = format!("{stem}.PrjPcb");
    if existing.iter().any(|n| n.eq_ignore_ascii_case(&full)) {
        return Err(format!("A project called {full} already exists"));
    }
    Ok(full)
}

/// Checks a template before it is used: the stack-up must be buildable and the board size positive.
pub fn check_template(opts: &ProjectTemplate) -> Result<(), String> {
    if template_stackup(opts)?.copper_layers().is_empty() {
        return Err("The stack-up has no copper layers".into());
    }
    if opts.board_w <= Nm::ZERO || opts.board_h <= Nm::ZERO {
        return Err("The board size must be positive".into());
    }
    Ok(())
}

/// Name of a project without its `.PrjPcb` extension (other names are kept as they are).
fn project_stem(name: &str) -> &str {
    let n = name.len();
    if n > ".PrjPcb".len() && name[n - 7..].eq_ignore_ascii_case(".prjpcb") {
        &name[..n - 7]
    } else {
        name
    }
}

/// The board of a template: its size and its stack-up (`Pcb::stackup`, copied into the document).
fn board_for(opts: &ProjectTemplate, stack: &Stackup) -> Pcb {
    // A new board has no board shape until one is defined (Define Board Shape from Selected Objects).
    Pcb {
        board_w: opts.board_w,
        board_h: opts.board_h,
        stackup: stack.clone(),
        no_board: true,
        ..Pcb::default()
    }
}

/// The default output set of a full project: Gerber, drill, pick and place, BOM, schematic and
/// board prints, STEP.
fn full_output_job() -> OutputJob {
    let item = |name: &str, kind: OutputKind, folder: &str| OutputItem {
        name: name.into(),
        enabled: true,
        kind,
        folder: folder.into(),
        variant: String::new(),
        settings: Default::default(),
    };
    OutputJob {
        name: "Full".into(),
        zip_sections: vec![],
        items: vec![
            item("Gerber", OutputKind::Gerber, "Gerber"),
            item("NC Drill", OutputKind::Drill, "Gerber"),
            item("Pick and Place", OutputKind::PickAndPlace, "Assembly"),
            item("Bill of Materials", OutputKind::Bom, "BOM"),
            item("Schematic Prints", OutputKind::SchematicPdf, "Documents"),
            item("Board Prints", OutputKind::BoardPdf { layers: vec![] }, "Documents"),
            item("STEP", OutputKind::Step, "3D"),
        ],
    }
}

/// Assembly holding one item per board document (at the origin, unrotated, visible).
fn assembly_of(boards: &[(u64, String)]) -> Assembly {
    Assembly {
        items: boards
            .iter()
            .map(|(id, name)| AssemblyItem {
                name: name.clone(),
                source: AssemblySource::Board { doc: *id },
                offset: [Nm::ZERO; 3],
                rot_deg: [0.0; 3],
                color: None,
                visible: true,
                locked: false,
                embedded: None,
            })
            .collect(),
        ..Default::default()
    }
}

/// Id and name source for new documents: ids come from `Workspace::next_id`, and names are kept
/// unique across every project of the workspace.
struct Names {
    next_id: u64,
    taken: HashSet<String>,
}

impl Names {
    fn of(ws: &Workspace) -> Names {
        Names {
            next_id: ws.next_id,
            taken: ws.projects.iter().flat_map(|p| p.docs.iter()).map(|d| d.name.clone()).collect(),
        }
    }

    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// `stem.ext`, or `stem2.ext`, `stem3.ext`, ... when that name is taken. Records the name.
    fn doc_name(&mut self, stem: &str, ext: &str) -> String {
        let mut n = 1;
        loop {
            let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem}{n}.{ext}") };
            if self.taken.insert(name.clone()) {
                return name;
            }
            n += 1;
        }
    }

    /// The first stem for which none of the standard document names is taken.
    fn free_stem(&self, base: &str) -> String {
        let mut n = 1;
        loop {
            let stem = if n == 1 { base.to_string() } else { format!("{base}{n}") };
            if STANDARD_EXTS.iter().all(|e| !self.taken.contains(&format!("{stem}.{e}"))) {
                return stem;
            }
            n += 1;
        }
    }
}

/// Creates a project `name` (with or without `.PrjPcb`) holding every standard document: one
/// schematic, one board built from `opts` and linked to a stack-up and a rules document (copies of
/// the board's stack and rules), an empty library, the variants, the default output job, an empty
/// drawing and an assembly with the board. Returns the index of the new project.
///
/// The document names are `<stem>.SchDoc`, `.PcbDoc`, `.StackupDoc`, `.RulesDoc`, `.LibDoc`,
/// `.VariantsDoc`, `.OutJob`, `.DrawDoc` and `.AsmDoc`; when the stem is taken in the workspace
/// a number is added to it. An invalid template falls back to the 2-layer default stack-up
/// (`check_template` tells the caller first).
pub fn new_full_project(ws: &mut Workspace, name: &str, opts: &ProjectTemplate) -> usize {
    let mut names = Names::of(ws);
    let stem = names.free_stem(project_stem(name));
    let stack = template_stackup(opts).unwrap_or_else(|_| Stackup::with_copper_layers(opts.copper_layers.max(2)));
    let rules = opts.rules.clone().unwrap_or_else(RuleSet::default_set);

    let mut docs = vec![];
    let mut origins: Vec<(u64, LibraryOrigin)> = vec![];
    let sch_id = names.id();
    docs.push(Document {
        id: sch_id,
        name: format!("{stem}.{SCH}"),
        kind: DocKind::Sheet(Box::new(Sheet {
            title: stem.clone(),
            ..Sheet::default()
        })),
    });

    let mut sheet_template = None;
    if let Some((item, t)) = &opts.sheet_template {
        let id = names.id();
        docs.push(Document {
            id,
            name: names.doc_name(&stem, TEMPLATE),
            kind: DocKind::SheetTemplate(Box::new(t.clone())),
        });
        origins.push((
            id,
            LibraryOrigin {
                library: StoreKind::Templates.key().into(),
                item: item.clone(),
            },
        ));
        sheet_template = Some(id);
    }

    let pcb_id = names.id();
    let stack_id = names.id();
    let rules_id = names.id();
    let mut pcb = board_for(opts, &stack);
    pcb.stackup_doc = Some(stack_id);
    pcb.rules_doc = Some(rules_id);
    pcb.rules = rules.clone();
    docs.push(Document {
        id: pcb_id,
        name: format!("{stem}.{PCB}"),
        kind: DocKind::Pcb(Box::new(pcb)),
    });
    if let Some((item, _)) = &opts.stackup {
        origins.push((
            stack_id,
            LibraryOrigin {
                library: StoreKind::Stackups.key().into(),
                item: item.clone(),
            },
        ));
    }
    docs.push(Document {
        id: stack_id,
        name: format!("{stem}.{STACKUP}"),
        kind: DocKind::Stackup(Box::new(stack)),
    });
    if let Some(item) = &opts.rules_item {
        origins.push((
            rules_id,
            LibraryOrigin {
                library: StoreKind::Rules.key().into(),
                item: item.clone(),
            },
        ));
    }
    docs.push(Document {
        id: rules_id,
        name: format!("{stem}.{RULES}"),
        kind: DocKind::Rules(Box::new(rules)),
    });

    let lib_id = names.id();
    docs.push(Document {
        id: lib_id,
        name: format!("{stem}.{LIB}"),
        kind: DocKind::Library(Box::default()),
    });
    let var_id = names.id();
    docs.push(Document {
        id: var_id,
        name: format!("{stem}.{VARIANTS}"),
        kind: DocKind::Variants,
    });
    let job_id = names.id();
    let job = opts.output_job.clone().unwrap_or_else(full_output_job);
    if let Some(item) = &opts.output_job_item {
        origins.push((
            job_id,
            LibraryOrigin {
                library: StoreKind::Outputs.key().into(),
                item: item.clone(),
            },
        ));
    }
    docs.push(Document {
        id: job_id,
        name: format!("{stem}.{OUTJOB}"),
        kind: DocKind::OutJob(Box::new(job)),
    });
    let draw_id = names.id();
    docs.push(Document {
        id: draw_id,
        name: format!("{stem}.{DRAW}"),
        kind: DocKind::Drawing(Box::default()),
    });
    let asm_id = names.id();
    let board_name = format!("{stem}.{PCB}");
    docs.push(Document {
        id: asm_id,
        name: format!("{stem}.{ASM}"),
        kind: DocKind::Assembly(Box::new(assembly_of(&[(pcb_id, board_name)]))),
    });

    ws.next_id = names.next_id;
    let mut project = Project {
        docs,
        origins,
        sheet_template,
        ..Project::new(format!("{stem}.PrjPcb"))
    };
    add_variants(&mut project, opts.variants.as_deref().unwrap_or(&[]));
    ws.projects.push(project);
    let pi = ws.projects.len() - 1;
    fill_default_drawing(&mut ws.projects[pi], draw_id);
    link_draftsman(&mut ws.projects[pi], job_id, draw_id);
    pi
}

/// Puts the variants of a library set into a new project: each named one (not "[No Variations]", not a
/// repeat) becomes a variant with its definition. The items are kept as they are, also those of designators
/// the project does not have yet.
fn add_variants(project: &mut Project, set: &[crate::model::Variant]) {
    for v in set {
        let name = v.name.trim();
        if name.is_empty() || name == crate::model::NO_VARIATION || project.variants.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            continue;
        }
        project.variants.push(name.to_string());
        project.variant_defs.push(crate::model::Variant {
            name: name.to_string(),
            items: v.items.clone(),
            alternates: v.alternates.clone(),
        });
    }
}

/// Adds the Draftsman Drawing output (printing drawing `draw`) to output job `job`, unless it has one.
fn link_draftsman(project: &mut Project, job: u64, draw: u64) {
    if let Some(DocKind::OutJob(j)) = project.docs.iter_mut().find(|d| d.id == job).map(|d| &mut d.kind) {
        if !j.items.iter().any(|i| matches!(i.kind, OutputKind::Drawing { .. })) {
            j.items.push(OutputItem {
                name: "Draftsman Drawing".into(),
                enabled: true,
                kind: OutputKind::Drawing { doc: draw },
                folder: "Documents".into(),
                variant: String::new(),
                settings: Default::default(),
            });
        }
    }
}

/// Gives drawing `draw_id` the default sheet of the project's first board (assembly, fabrication,
/// drill table, layer stack, notes) when it is still empty.
fn fill_default_drawing(project: &mut Project, draw_id: u64) {
    let Some(board) = find_doc_id(&project.docs, |k| matches!(k, DocKind::Pcb(_))) else {
        return;
    };
    let drawing = crate::output::drawing::default_drawing(project, board);
    if let Some(DocKind::Drawing(d)) = project.docs.iter_mut().find(|d| d.id == draw_id).map(|d| &mut d.kind) {
        if d.sheets.is_empty() {
            **d = drawing;
        }
    }
}

/// The id of the first document of project `docs` for which `f` holds.
fn find_doc_id(docs: &[Document], f: fn(&DocKind) -> bool) -> Option<u64> {
    docs.iter().find(|d| f(&d.kind)).map(|d| d.id)
}

fn is_stackup(k: &DocKind) -> bool {
    matches!(k, DocKind::Stackup(_))
}

fn is_rules(k: &DocKind) -> bool {
    matches!(k, DocKind::Rules(_))
}

/// Adds to project `pi` the standard documents it lacks, and links its boards to the stack-up and
/// rules documents (made from the first board). Legacy `Project::output_job` becomes the OutJob
/// document (or the default "Full" job when it is empty). Idempotent: a second call adds nothing.
/// Returns one line per thing added; empty when the project was already complete.
pub fn complete_project(ws: &mut Workspace, pi: usize) -> Vec<String> {
    if pi >= ws.projects.len() {
        return vec![];
    }
    let mut names = Names::of(ws);
    // The project is worked on as an owned value and put back at the end.
    let mut project = std::mem::replace(&mut ws.projects[pi], Project::new(String::new()));
    let stem = project_stem(&project.name).to_string();
    let mut added: Vec<String> = vec![];
    let mut links = 0;

    if find_doc_id(&project.docs, |k| matches!(k, DocKind::Sheet(_))).is_none() {
        let name = names.doc_name(&stem, SCH);
        added.push(name.clone());
        project.docs.push(Document {
            id: names.id(),
            name,
            kind: DocKind::Sheet(Box::new(Sheet {
                title: stem.clone(),
                ..Sheet::default()
            })),
        });
    }
    if find_doc_id(&project.docs, |k| matches!(k, DocKind::Pcb(_))).is_none() {
        let defaults = ProjectTemplate::default();
        let stack = template_stackup(&defaults).unwrap_or_default();
        let name = names.doc_name(&stem, PCB);
        added.push(name.clone());
        project.docs.push(Document {
            id: names.id(),
            name,
            kind: DocKind::Pcb(Box::new(board_for(&defaults, &stack))),
        });
    }

    // Stack-up and rules: documents made from the first board; then every board without a live link.
    let first = project.docs.iter().find_map(|d| match &d.kind {
        DocKind::Pcb(p) => Some((p.stackup.clone(), p.rules.clone())),
        _ => None,
    });
    if let Some((stack, rules)) = first {
        let stack_doc = match find_doc_id(&project.docs, is_stackup) {
            Some(id) => id,
            None => {
                let (id, name) = (names.id(), names.doc_name(&stem, STACKUP));
                added.push(name.clone());
                project.docs.push(Document {
                    id,
                    name,
                    kind: DocKind::Stackup(Box::new(stack)),
                });
                id
            }
        };
        let rules_doc = match find_doc_id(&project.docs, is_rules) {
            Some(id) => id,
            None => {
                let (id, name) = (names.id(), names.doc_name(&stem, RULES));
                added.push(name.clone());
                project.docs.push(Document {
                    id,
                    name,
                    kind: DocKind::Rules(Box::new(rules)),
                });
                id
            }
        };
        let live = |docs: &[Document], id: Option<u64>, f: fn(&DocKind) -> bool| id.is_some_and(|id| docs.iter().any(|d| d.id == id && f(&d.kind)));
        let stack_ok: Vec<bool> = project
            .docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Pcb(p) => Some(live(&project.docs, p.stackup_doc, is_stackup)),
                _ => None,
            })
            .collect();
        let rules_ok: Vec<bool> = project
            .docs
            .iter()
            .filter_map(|d| match &d.kind {
                DocKind::Pcb(p) => Some(live(&project.docs, p.rules_doc, is_rules)),
                _ => None,
            })
            .collect();
        let mut boards = 0;
        for d in project.docs.iter_mut() {
            let DocKind::Pcb(p) = &mut d.kind else { continue };
            if !stack_ok[boards] {
                p.stackup_doc = Some(stack_doc);
                links += 1;
            }
            if !rules_ok[boards] {
                p.rules_doc = Some(rules_doc);
                links += 1;
            }
            boards += 1;
        }
    }

    if find_doc_id(&project.docs, |k| matches!(k, DocKind::Library(_))).is_none() {
        let name = names.doc_name(&stem, LIB);
        added.push(name.clone());
        project.docs.push(Document {
            id: names.id(),
            name,
            kind: DocKind::Library(Box::default()),
        });
    }
    if find_doc_id(&project.docs, |k| matches!(k, DocKind::Variants)).is_none() {
        let name = names.doc_name(&stem, VARIANTS);
        added.push(name.clone());
        project.docs.push(Document {
            id: names.id(),
            name,
            kind: DocKind::Variants,
        });
    }
    if find_doc_id(&project.docs, |k| matches!(k, DocKind::OutJob(_))).is_none() {
        let name = names.doc_name(&stem, OUTJOB);
        let legacy = !project.output_job.items.is_empty();
        let job = if legacy { std::mem::take(&mut project.output_job) } else { full_output_job() };
        added.push(if legacy {
            format!("{name} (legacy output job converted, {} output(s))", job.items.len())
        } else {
            format!("{name} (default outputs, {} output(s))", job.items.len())
        });
        project.docs.push(Document {
            id: names.id(),
            name,
            kind: DocKind::OutJob(Box::new(job)),
        });
    }
    if find_doc_id(&project.docs, |k| matches!(k, DocKind::Drawing(_))).is_none() {
        let name = names.doc_name(&stem, DRAW);
        added.push(name.clone());
        let draw_id = names.id();
        project.docs.push(Document {
            id: draw_id,
            name,
            kind: DocKind::Drawing(Box::default()),
        });
        fill_default_drawing(&mut project, draw_id);
        if let Some(job) = find_doc_id(&project.docs, |k| matches!(k, DocKind::OutJob(_))) {
            link_draftsman(&mut project, job, draw_id);
        }
    }
    if find_doc_id(&project.docs, |k| matches!(k, DocKind::Assembly(_))).is_none() {
        let name = names.doc_name(&stem, ASM);
        added.push(name.clone());
        let boards: Vec<(u64, String)> = project
            .docs
            .iter()
            .filter(|d| matches!(d.kind, DocKind::Pcb(_)))
            .map(|d| (d.id, d.name.clone()))
            .collect();
        project.docs.push(Document {
            id: names.id(),
            name,
            kind: DocKind::Assembly(Box::new(assembly_of(&boards))),
        });
    }

    if links > 0 {
        let synced = sync_project(&mut project);
        added.push(format!(
            "{links} board link(s) to the stack-up / rules documents; {} board(s) synced",
            synced.len()
        ));
    }
    ws.projects[pi] = project;
    ws.next_id = names.next_id;
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_workspace, workspace_from_json, DocKind};

    fn kinds_of(p: &Project) -> Vec<&'static str> {
        p.docs
            .iter()
            .map(|d| match &d.kind {
                DocKind::Sheet(_) => "sheet",
                DocKind::Pcb(_) => "pcb",
                DocKind::Bom => "bom",
                DocKind::Script(_) => "script",
                DocKind::Stackup(_) => "stackup",
                DocKind::Rules(_) => "rules",
                DocKind::Library(_) => "library",
                DocKind::Variants => "variants",
                DocKind::OutJob(_) => "outjob",
                DocKind::Drawing(_) => "drawing",
                DocKind::Assembly(_) => "assembly",
                DocKind::SheetTemplate(_) => "sheet_template",
                DocKind::LibDoc(_) => "library_view",
            })
            .collect()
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

    fn ws_empty() -> Workspace {
        Workspace {
            name: "T".into(),
            projects: vec![],
            next_id: 1,
            format: crate::model::WORKSPACE_FORMAT,
        }
    }

    #[test]
    fn new_full_project_has_every_standard_document_with_the_expected_names() {
        let mut ws = ws_empty();
        let pi = new_full_project(&mut ws, "Amp", &ProjectTemplate::default());
        let p = &ws.projects[pi];
        assert_eq!(p.name, "Amp.PrjPcb");
        assert_eq!(
            kinds_of(p),
            ["sheet", "pcb", "stackup", "rules", "library", "variants", "outjob", "drawing", "assembly"]
        );
        let names: Vec<&str> = p.docs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Amp.SchDoc",
                "Amp.PcbDoc",
                "Amp.StackupDoc",
                "Amp.RulesDoc",
                "Amp.LibDoc",
                "Amp.VariantsDoc",
                "Amp.OutJob",
                "Amp.DrawDoc",
                "Amp.AsmDoc"
            ]
        );
        let ids: HashSet<u64> = p.docs.iter().map(|d| d.id).collect();
        assert_eq!(ids.len(), 9, "ids are unique");
        assert_eq!(ws.next_id, 10, "ids come from next_id");
    }

    #[test]
    fn the_board_is_linked_to_its_stack_up_and_rules_documents() {
        let mut ws = ws_empty();
        let pi = new_full_project(&mut ws, "Amp", &ProjectTemplate::default());
        let p = &ws.projects[pi];
        let b = board_of(p);
        let stack_id = b.stackup_doc.expect("stack-up linked");
        let rules_id = b.rules_doc.expect("rules linked");
        assert_eq!(crate::project::sync::stackup_doc(p, stack_id), Some(&b.stackup));
        assert_eq!(crate::project::sync::rules_doc(p, rules_id), Some(&b.rules));
        assert_eq!(b.rules.name, "Default");
        // Assembly holds the board.
        let asm = p.docs.iter().find_map(|d| match &d.kind {
            DocKind::Assembly(a) => Some(a),
            _ => None,
        });
        let pcb_id = p.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).unwrap().id;
        assert_eq!(asm.unwrap().items.len(), 1);
        assert_eq!(asm.unwrap().items[0].source, AssemblySource::Board { doc: pcb_id });
    }

    #[test]
    fn the_template_sets_layers_thickness_hdi_and_size() {
        let mut ws = ws_empty();
        let opts = ProjectTemplate {
            copper_layers: 4,
            thickness_mm: 1.2,
            hdi: PresetKind::Hdi1N1,
            board_w: Nm::from_mm(100.0),
            board_h: Nm::from_mm(50.0),
            ..Default::default()
        };
        check_template(&opts).unwrap();
        let pi = new_full_project(&mut ws, "Hdi", &opts);
        let b = board_of(&ws.projects[pi]);
        assert_eq!((b.board_w, b.board_h), (Nm::from_mm(100.0), Nm::from_mm(50.0)));
        assert_eq!(b.stackup.copper_layers().len(), 4);
        let total: i64 = b.stackup.layers.iter().map(|l| l.thickness.0).sum();
        assert!((total - Nm::from_mm(1.2).0).abs() < 10_000, "total {total}");
    }

    #[test]
    fn invalid_templates_are_refused_by_check() {
        assert!(check_template(&ProjectTemplate {
            copper_layers: 3,
            ..Default::default()
        })
        .is_err());
        assert!(check_template(&ProjectTemplate {
            thickness_mm: 0.01,
            ..Default::default()
        })
        .is_err());
        assert!(check_template(&ProjectTemplate {
            board_w: Nm::ZERO,
            ..Default::default()
        })
        .is_err());
    }

    #[test]
    fn a_new_full_project_is_unchanged_by_sync() {
        let mut ws = ws_empty();
        let pi = new_full_project(&mut ws, "Amp", &ProjectTemplate::default());
        assert!(sync_project(&mut ws.projects[pi]).is_empty());
    }

    #[test]
    fn new_full_project_names_avoid_taken_stems() {
        let mut ws = ws_empty();
        new_full_project(&mut ws, "Amp", &ProjectTemplate::default());
        let pi = new_full_project(&mut ws, "Amp", &ProjectTemplate::default());
        assert_eq!(ws.projects[pi].name, "Amp2.PrjPcb");
        assert_eq!(ws.projects[pi].docs[0].name, "Amp2.SchDoc");
        // Ids and links still refer to the documents of their own project.
        let b = board_of(&ws.projects[pi]);
        assert!(crate::project::sync::stackup_doc(&ws.projects[pi], b.stackup_doc.unwrap()).is_some());
    }

    #[test]
    fn complete_project_adds_the_missing_documents_once() {
        let mut ws = demo_workspace();
        let pi = ws.projects.iter().position(|p| p.name == "DemoBoard.PrjPcb").unwrap();
        let added = complete_project(&mut ws, pi);
        let p = &ws.projects[pi];
        assert_eq!(
            kinds_of(p),
            ["sheet", "pcb", "bom", "script", "stackup", "rules", "library", "variants", "outjob", "drawing", "assembly"]
        );
        assert_eq!(added.len(), 8, "seven documents and the link summary: {added:?}");
        let b = board_of(p);
        assert!(b.stackup_doc.is_some() && b.rules_doc.is_some());
        assert!(sync_project(&mut ws.projects[pi]).is_empty());
        // The demo board keeps its own stack and rules as copies of the new documents.
        let DocKind::Pcb(demo) = &ws.projects[pi].docs[1].kind else { panic!() };
        assert_eq!(demo.nets.len(), 3, "the board itself is unchanged");

        let before = serde_json::to_value(&ws).unwrap();
        assert!(complete_project(&mut ws, pi).is_empty(), "second call adds nothing");
        assert_eq!(serde_json::to_value(&ws).unwrap(), before);
    }

    #[test]
    fn complete_project_converts_the_legacy_output_job() {
        let mut ws = demo_workspace();
        let pi = 0;
        ws.projects[pi].output_job = OutputJob {
            name: "Old".into(),
            items: vec![OutputItem {
                name: "Gerber".into(),
                enabled: true,
                kind: OutputKind::Gerber,
                folder: "G".into(),
                variant: String::new(),
                settings: Default::default(),
            }],
            zip_sections: vec![],
        };
        complete_project(&mut ws, pi);
        let p = &ws.projects[pi];
        assert!(p.output_job.items.is_empty(), "legacy job moved");
        let job = p.docs.iter().find_map(|d| match &d.kind {
            DocKind::OutJob(j) => Some(j),
            _ => None,
        });
        let job = job.expect("OutJob document");
        assert_eq!(job.name, "Old");
        assert_eq!(job.items.len(), 2, "the legacy output and the Draftsman Drawing");
    }

    #[test]
    fn complete_project_on_a_full_project_adds_nothing() {
        let mut ws = ws_empty();
        let pi = new_full_project(&mut ws, "Amp", &ProjectTemplate::default());
        assert!(complete_project(&mut ws, pi).is_empty());
    }

    /// A library folder that does not exist: only the built-in items are there.
    fn no_library() -> &'static Path {
        Path::new("/nonexistent-pcbcraft-library-for-tests")
    }

    fn library_opts(stack: &str, template: &str) -> ProjectTemplate {
        ProjectTemplate {
            stackup: Some(library_stackup(no_library(), stack).unwrap()),
            sheet_template: Some(library_template(no_library(), template).unwrap()),
            ..Default::default()
        }
    }

    #[test]
    fn project_from_library_has_the_template_and_the_chosen_stackup() {
        let mut ws = ws_empty();
        let opts = library_opts("4 layers 1.6 mm", "Standard A4");
        let pi = create_project(&mut ws, "Amp", "", &opts).unwrap();
        let p = &ws.projects[pi];
        assert_eq!(
            kinds_of(p),
            [
                "sheet",
                "sheet_template",
                "pcb",
                "stackup",
                "rules",
                "library",
                "variants",
                "outjob",
                "drawing",
                "assembly"
            ]
        );
        let tid = p.sheet_template.expect("sheet_template points to a document");
        let tdoc = p.docs.iter().find(|d| d.id == tid).unwrap();
        assert_eq!(tdoc.name, "Amp.TitleBlockDoc");
        assert!(matches!(&tdoc.kind, DocKind::SheetTemplate(t) if **t == SheetTemplate::default()));
        let b = board_of(p);
        let sid = b.stackup_doc.expect("board linked to the stack-up document");
        assert_eq!(crate::project::sync::stackup_doc(p, sid).unwrap().copper_layers().len(), 4);
        assert_eq!(b.stackup.copper_layers().len(), 4, "the board takes the chosen stack-up");
        assert_eq!(origin_of_doc(p, tid), Some(("templates", "Standard A4")));
        assert_eq!(origin_of_doc(p, sid), Some(("stackups", "4 layers 1.6 mm")));
    }

    fn origin_of_doc(p: &Project, id: u64) -> Option<(&str, &str)> {
        p.origins.iter().find(|(d, _)| *d == id).map(|(_, o)| (o.library.as_str(), o.item.as_str()))
    }

    #[test]
    fn a_project_without_library_items_has_no_template_document() {
        let mut ws = ws_empty();
        let pi = create_project(&mut ws, "Plain", "", &ProjectTemplate::default()).unwrap();
        assert_eq!(ws.projects[pi].sheet_template, None);
        assert!(ws.projects[pi].origins.is_empty());
        assert!(!kinds_of(&ws.projects[pi]).contains(&"sheet_template"));
    }

    #[test]
    fn create_project_refuses_empty_and_duplicate_names() {
        let mut ws = ws_empty();
        assert!(create_project(&mut ws, "  ", "", &ProjectTemplate::default()).is_err());
        assert!(create_project(&mut ws, ".PrjPcb", "", &ProjectTemplate::default()).is_err());
        create_project(&mut ws, "Amp", "", &ProjectTemplate::default()).unwrap();
        let err = create_project(&mut ws, "amp.PrjPcb", "", &ProjectTemplate::default()).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(ws.projects.len(), 1, "a refused name adds nothing");
    }

    #[test]
    fn create_project_keeps_the_folder_and_checks_the_stackup() {
        let mut ws = ws_empty();
        let pi = create_project(&mut ws, "Amp", "  /boards/amp ", &ProjectTemplate::default()).unwrap();
        assert_eq!(ws.projects[pi].folder, "/boards/amp");
        let bad = ProjectTemplate {
            stackup: Some((
                "Empty".into(),
                Stackup {
                    layers: vec![],
                    ..Stackup::default()
                },
            )),
            ..Default::default()
        };
        assert!(create_project(&mut ws, "Bad", "", &bad).is_err());
        assert_eq!(ws.projects.len(), 1);
    }

    #[test]
    fn unknown_library_names_are_errors() {
        assert!(library_template(no_library(), "Nope").is_err());
        assert!(library_stackup(no_library(), "Nope").is_err());
    }

    #[test]
    fn old_saves_load_and_complete_once() {
        for json in [
            include_str!("../../tests/fixtures/workspace_v0.json"),
            include_str!("../../tests/fixtures/workspace_v1.json"),
        ] {
            let mut ws = workspace_from_json(json).unwrap();
            for pi in 0..ws.projects.len() {
                complete_project(&mut ws, pi);
                assert!(complete_project(&mut ws, pi).is_empty());
                assert!(sync_project(&mut ws.projects[pi]).is_empty());
            }
        }
    }
}

#[cfg(test)]
mod store_copy_tests {
    //! A project's title block, stack-up, rules and output job are copies of the general items it was made from:
    //! editing them changes the project only, and the library store files are never written.
    use super::*;
    use crate::project::library_store::{self as store, StoreKind};

    #[test]
    fn project_template_edits_do_not_touch_the_library_store() {
        let dir = std::env::temp_dir().join(format!("pcbcraft-template-copy-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let kinds = [StoreKind::Templates, StoreKind::Stackups, StoreKind::Rules, StoreKind::Outputs];
        let before = kinds.map(|k| store::items(&dir, k));
        let opts = ProjectTemplate {
            stackup: Some(library_stackup(&dir, "4 layers 1.6 mm").unwrap()),
            sheet_template: Some(library_template(&dir, "Standard A4").unwrap()),
            rules: Some(RuleSet::default_set()),
            rules_item: Some("Default rules".into()),
            output_job: Some(OutputJob::default()),
            output_job_item: Some("Full output".into()),
            ..Default::default()
        };
        let mut ws = Workspace {
            name: "T".into(),
            projects: vec![],
            next_id: 1,
            format: crate::model::WORKSPACE_FORMAT,
        };
        let pi = create_project(&mut ws, "Amp", "", &opts).unwrap();

        // Each document says which general item it was copied from.
        let p = &ws.projects[pi];
        let origin = |id: u64| crate::project::store_ops::origin_of(p, id).map(|o| (o.library.clone(), o.item.clone()));
        let of_kind = |f: fn(&DocKind) -> bool| p.docs.iter().find(|d| f(&d.kind)).map(|d| d.id).unwrap();
        let sheet_id = of_kind(|k| matches!(k, DocKind::SheetTemplate(_)));
        let stack_id = of_kind(|k| matches!(k, DocKind::Stackup(_)));
        let rules_id = of_kind(|k| matches!(k, DocKind::Rules(_)));
        let job_id = of_kind(|k| matches!(k, DocKind::OutJob(_)));
        assert_eq!(origin(sheet_id), Some(("templates".into(), "Standard A4".into())));
        assert_eq!(origin(stack_id), Some(("stackups".into(), "4 layers 1.6 mm".into())));
        assert_eq!(origin(rules_id), Some(("rules".into(), "Default rules".into())));
        assert_eq!(origin(job_id), Some(("outputs".into(), "Full output".into())));

        // Edit each copy in the project.
        for d in ws.projects[pi].docs.iter_mut() {
            match &mut d.kind {
                DocKind::SheetTemplate(t) => **t = SheetTemplate::default(),
                DocKind::Stackup(s) => **s = Stackup::with_copper_layers(2),
                DocKind::Rules(r) => **r = RuleSet::default_set(),
                DocKind::OutJob(j) => j.name = "Edited in this project".into(),
                _ => {}
            }
        }
        // The general items and their files are unchanged, and no store file was written.
        assert_eq!(kinds.map(|k| store::items(&dir, k)), before);
        for k in kinds {
            assert!(!store::path(&dir, k).exists(), "{k:?} was written");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
