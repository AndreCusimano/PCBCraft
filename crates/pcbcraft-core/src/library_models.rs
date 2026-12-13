//! 3D model files of the libraries and of the project libraries.
//!
//! A library folder (`<library>/`) keeps its models in `3D Models/`, and a footprint refers to them as
//! `${LIB}/3D Models/<file>`. A project keeps the models of its project library in `<project>/Libs/3D
//! Models/`, referenced as `${KIPRJMOD}/Libs/3D Models/<file>`. Next to each model file its sidecar
//! `<file>.pcbmesh` holds the tessellated meshes (see `mesh3d::sidecar`).
//!
//! `plan` decides what collecting the models of a set of footprints into such a folder does: which files
//! are copied (a name already taken by different bytes gets `-2`, `-3`, ...; the same bytes are reused),
//! which references are rewritten, and which references cannot be found (they stay as they are). `apply`
//! does it. `collect_library` and `localize_project` are the two entry points; `start_prebuild` builds the
//! sidecars on a worker thread with a progress counter for the status bar.

use crate::library::Library;
use crate::mesh3d::model_paths::{self, ModelContext};
use crate::mesh3d::sidecar;
use crate::model::FootprintDef;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// The variable a library's model references start with.
pub const LIB_PREFIX: &str = "${LIB}";
/// The text a project library's model references start with (`KIPRJMOD` is the project folder).
pub const PROJECT_LIBS_PREFIX: &str = "${KIPRJMOD}/Libs";

/// Where a set of models lives: `root` is the folder the references are relative to (a library folder, or
/// a project's `Libs` folder), `prefix` the text the rewritten references start with.
#[derive(Clone, Copy, Debug)]
pub struct Home<'a> {
    pub root: &'a Path,
    pub prefix: &'a str,
}

impl Home<'_> {
    /// The folder the model files go in: `<root>/3D Models`.
    pub fn models_dir(&self) -> PathBuf {
        self.root.join(sidecar::MODELS_FOLDER)
    }

    /// The reference to a file of the models folder.
    fn reference(&self, name: &str) -> String {
        format!("{}/{}/{}", self.prefix, sidecar::MODELS_FOLDER, name)
    }
}

/// A file to copy into the models folder. `identical`: the folder already holds a file with the same bytes
/// under `name`, so only its sidecar may be copied.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub from: PathBuf,
    pub name: String,
    pub identical: bool,
}

/// A model reference to write: footprint `footprint`, model `model`, the new path, and the file it names.
#[derive(Clone, Debug, PartialEq)]
pub struct Rewrite {
    pub footprint: usize,
    pub model: usize,
    pub path: String,
    pub file: PathBuf,
}

/// What collecting does, before anything is written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub copies: Vec<Copy>,
    pub rewrites: Vec<Rewrite>,
    /// References that could not be found: "reference: reason". They are left as they are.
    pub missing: Vec<String>,
    /// Every model file the references name inside the home after the change (for the sidecars).
    pub files: Vec<PathBuf>,
}

/// What `apply` did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub copied: usize,
    pub reused: usize,
    pub rewritten: usize,
    pub missing: Vec<String>,
    /// Model files now in the home, for the sidecars.
    pub files: Vec<PathBuf>,
}

impl Report {
    /// One line for the status bar and the tree's message line.
    pub fn summary(&self) -> String {
        let mut s = format!(
            "3D models: {} copied, {} already there, {} references rewritten",
            self.copied, self.reused, self.rewritten
        );
        if !self.missing.is_empty() {
            s.push_str(&format!(", {} missing: {}", self.missing.len(), self.missing.join("; ")));
        }
        s
    }
}

/// True when `file` is inside `root` (lexically, or after resolving links).
fn inside(file: &Path, root: &Path) -> bool {
    file.starts_with(root)
        || std::fs::canonicalize(file)
            .ok()
            .zip(std::fs::canonicalize(root).ok())
            .is_some_and(|(f, r)| f.starts_with(r))
}

/// `file` relative to `root`, with `/` separators ("3D Models/x.stp"), for a file inside it.
fn relative(file: &Path, root: &Path) -> Option<String> {
    let rel: PathBuf = match file.strip_prefix(root) {
        Ok(p) => p.to_path_buf(),
        Err(_) => {
            let f = std::fs::canonicalize(file).ok()?;
            let r = std::fs::canonicalize(root).ok()?;
            f.strip_prefix(&r).ok()?.to_path_buf()
        }
    };
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(ma), Ok(mb)) if ma.len() == mb.len() => match (std::fs::read(a), std::fs::read(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        },
        _ => false,
    }
}

/// The name a source file gets in the models folder: its own name when free or holding the same bytes,
/// else `stem-2.ext`, `stem-3.ext`, ... Names chosen by this plan are in `planned` (name -> source).
fn choose_name(src: &Path, dir: &Path, planned: &mut HashMap<String, PathBuf>) -> Option<(String, bool)> {
    let base = src.file_name()?.to_string_lossy().into_owned();
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| base.clone());
    let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for n in 1.. {
        let cand = if n == 1 { base.clone() } else { format!("{stem}-{n}{ext}") };
        if planned.contains_key(&cand) {
            continue;
        }
        let target = dir.join(&cand);
        if target.is_file() {
            if same_bytes(&target, src) {
                planned.insert(cand.clone(), src.to_path_buf());
                return Some((cand, true));
            }
            continue;
        }
        planned.insert(cand.clone(), src.to_path_buf());
        return Some((cand, false));
    }
    None
}

/// Plans collecting the models of `footprints` into `home`. Nothing is written. `ctx` resolves the
/// references (its `library_dir` or `project_dir` should be the home's owner, so that `${LIB}` and
/// `${KIPRJMOD}` resolve).
pub fn plan(footprints: &[FootprintDef], home: &Home, ctx: &ModelContext) -> Plan {
    let dir = home.models_dir();
    let mut out = Plan::default();
    let mut by_source: HashMap<PathBuf, String> = HashMap::new();
    let mut planned: HashMap<String, PathBuf> = HashMap::new();
    for (fi, fp) in footprints.iter().enumerate() {
        for (mi, m) in fp.models.iter().enumerate() {
            let r = match model_paths::resolve(&m.path, ctx) {
                Ok(r) => r,
                Err(e) => {
                    out.missing.push(format!("{}: {e}", m.path));
                    continue;
                }
            };
            let (path, file) = if inside(&r.file, home.root) {
                // Already in the home (any folder of it): only the reference is made relative to it.
                let Some(rel) = relative(&r.file, home.root) else { continue };
                (format!("{}/{}", home.prefix, rel), r.file.clone())
            } else {
                let name = match by_source.get(&r.file) {
                    Some(n) => n.clone(),
                    None => {
                        let Some((name, identical)) = choose_name(&r.file, &dir, &mut planned) else {
                            continue;
                        };
                        by_source.insert(r.file.clone(), name.clone());
                        out.copies.push(Copy {
                            from: r.file.clone(),
                            name: name.clone(),
                            identical,
                        });
                        name
                    }
                };
                (home.reference(&name), dir.join(&name))
            };
            if !out.files.contains(&file) {
                out.files.push(file.clone());
            }
            if path != m.path {
                out.rewrites.push(Rewrite {
                    footprint: fi,
                    model: mi,
                    path,
                    file,
                });
            }
        }
    }
    out
}

/// Does the plan: copies the files (and the sidecars that go with them), writes the rewritten references
/// into `footprints`. The caller saves the footprints.
pub fn apply(plan: &Plan, footprints: &mut [FootprintDef], home: &Home) -> Result<Report, String> {
    let dir = home.models_dir();
    let mut report = Report {
        missing: plan.missing.clone(),
        ..Default::default()
    };
    if !plan.copies.is_empty() {
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    for c in &plan.copies {
        let to = dir.join(&c.name);
        if !c.identical {
            std::fs::copy(&c.from, &to).map_err(|e| format!("cannot copy {} to {}: {e}", c.from.display(), to.display()))?;
            report.copied += 1;
        } else {
            report.reused += 1;
        }
        // The sidecar of the source goes along when the copy has none (its header matches the same bytes).
        let (src_sc, dst_sc) = (sidecar::path_of(&c.from), sidecar::path_of(&to));
        if src_sc.is_file() && !dst_sc.exists() {
            let _ = std::fs::copy(&src_sc, &dst_sc);
        }
    }
    for rw in &plan.rewrites {
        if let Some(m) = footprints.get_mut(rw.footprint).and_then(|f| f.models.get_mut(rw.model)) {
            m.path = rw.path.clone();
            report.rewritten += 1;
        }
    }
    report.files = plan.files.clone();
    Ok(report)
}

/// Collects the models of library `lib` into its `3D Models` folder, rewrites its footprints' references and
/// saves the library. Missing sources are reported and left as they are.
pub fn collect_library(lib: &mut Library) -> Result<Report, String> {
    let root = lib.dir.clone();
    let home = Home {
        root: &root,
        prefix: LIB_PREFIX,
    };
    let ctx = ModelContext {
        library_dir: Some(root.clone()),
        ..Default::default()
    };
    let p = plan(&lib.footprints, &home, &ctx);
    let report = apply(&p, &mut lib.footprints, &home)?;
    if report.copied + report.rewritten + report.reused > 0 {
        lib.save()?;
    }
    Ok(report)
}

/// Collects the models of a project library's footprints into `<project>/Libs/3D Models` and rewrites their
/// references (the caller stores the footprints). `lib_dir` is the general library they came from, if any.
pub fn localize_project(footprints: &mut [FootprintDef], project_dir: &Path, lib_dir: Option<&Path>) -> Result<Report, String> {
    let root = project_dir.join("Libs");
    let home = Home {
        root: &root,
        prefix: PROJECT_LIBS_PREFIX,
    };
    let ctx = ModelContext {
        project_dir: Some(project_dir.to_path_buf()),
        library_dir: lib_dir.map(Path::to_path_buf),
        ..Default::default()
    };
    let p = plan(footprints, &home, &ctx);
    apply(&p, footprints, &home)
}

/// Makes the `${LIB}` references of `def` absolute (`${LIB}/3D Models/x.stp` becomes `<lib_dir>/3D Models/x.stp`).
/// A footprint copied from a general library into a board or a project library is anchored this way: the
/// board has no library folder of its own, so its copy must still name the models. Returns the number of
/// references changed.
pub fn anchor_lib_refs(def: &mut FootprintDef, lib_dir: &Path) -> usize {
    if lib_dir.as_os_str().is_empty() {
        return 0;
    }
    let base = lib_dir.display().to_string();
    let mut n = 0;
    for m in def.models.iter_mut() {
        if let Some(rest) = m.path.strip_prefix(LIB_PREFIX) {
            m.path = format!("{base}{rest}");
            n += 1;
        }
    }
    n
}

/// Progress of a background sidecar build: files done of total, and whether the build has ended.
#[derive(Debug, Default)]
pub struct Job {
    pub total: AtomicUsize,
    pub done: AtomicUsize,
    pub finished: AtomicBool,
}

/// Builds the sidecars of `files` on a worker thread (through the model store, so an open view shares the
/// result). The returned job reports the progress.
pub fn start_prebuild(files: Vec<PathBuf>) -> Arc<Job> {
    let job = Arc::new(Job::default());
    job.total.store(files.len(), Ordering::SeqCst);
    let j = job.clone();
    let spawned = std::thread::Builder::new().name("pcbcraft-sidecars".into()).spawn(move || {
        for f in &files {
            let _ = model_paths::loader().blocking_in(f, true);
            j.done.fetch_add(1, Ordering::SeqCst);
        }
        j.finished.store(true, Ordering::SeqCst);
    });
    if spawned.is_err() {
        job.finished.store(true, Ordering::SeqCst);
    }
    job
}

/// Builds the sidecars of `files` now, on this thread (tests). Returns the count built.
#[cfg(test)]
pub fn prebuild(files: &[PathBuf]) -> usize {
    files.iter().filter(|f| model_paths::loader().blocking_in(f, true).is_ok()).count()
}

#[cfg(test)]
mod tests;
