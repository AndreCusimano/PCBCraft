//! Locating and loading the 3D model files a footprint refers to.
//!
//! - Paths may use `${NAME}` variables: `${KICAD6_3DMODEL_DIR}` … `${KICAD10_3DMODEL_DIR}` and
//!   `${KISYS3DMOD}` (the environment variable of the same name, else the `3dmodels` folder of a local
//!   KiCad installation, see `interop::kicad::shared_dir`), `${KIPRJMOD}` (the project folder), and the
//!   variables the person defined in Preferences (`ModelContext::vars`, which win over the rest).
//! - Relative paths are taken from the project folder, then from the library folder.
//! - KiCad libraries ship each model as STEP and as VRML. STEP is read by `interop::step` (tessellated
//!   B-rep); a `.step`/`.stp` reference is used as it is, and a `.wrl` reference falls back to a
//!   `.step` twin only if that one is readable.
//! - `${LIB}` is the folder of the component library (`ModelContext::library_dir`); library models are
//!   `${LIB}/3D Models/<file>` (see `library_models`).
//! - Loaded meshes are cached per file, keyed by path and modification time. A model inside a library
//!   (or a project's `Libs` folder) keeps its meshes in a sidecar file next to it (`sidecar`), so it is
//!   tessellated once, wherever the library is opened; any other model uses the OS disk cache.
//!
//! Units and axes of loaded files (`load_model`): STL and OBJ are taken as millimetres, as they are.
//! VRML (`.wrl`, `.vrml`, `.wrl.gz`) is taken as KiCad does for its libraries: 0.1 inch units, so each
//! coordinate is multiplied by `VRML_UNIT_MM` (2.54); the axes are kept (VRML is y up, and the
//! footprint's `rotate` turns it, see `build::model_body`). STEP is taken as it is (its own axes; the
//! user's Solid Edge models are y up as well, and their footprints carry the same `rotate -90`).
//!
//! Placement figures (`build::model_body`), fitted on 127 single-model footprints of the user's KiCad
//! library by comparing the placed model boxes with the pads: the KiCad angles turn the model the
//! other way round than the right-hand rule, and the offset is not mirrored. With that, SMD packages
//! sit on the board (the old convention buried SON50P150X150X80-6N, RHL_R-PVQFN-N20 and F_2410 under
//! it), 2x20 and 1x10 pin headers stand with
//! the 3 mm tail below and the 8.5 mm mating pin above, and the USB-C shells cover their pads (pad
//! overlap IoU went from 0.08-0.17 to 0.60-0.65 on the three USB-C connectors).
//!
//! No VRML file is installed on the development machine: the VRML convention above is not checked
//! against a real VRML model.

use super::{model_cache, sidecar, Mesh};
use crate::interop::kicad::shared_dir;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::SystemTime;

/// Millimetres per VRML unit of KiCad library models (0.1 inch).
pub const VRML_UNIT_MM: f32 = 2.54;

/// What the path resolver may use besides the path itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelContext {
    /// Folder of the saved project (`${KIPRJMOD}`, and the first folder for relative paths).
    pub project_dir: Option<PathBuf>,
    /// Folder of the local component library (second folder for relative paths).
    pub library_dir: Option<PathBuf>,
    /// User-defined variables (Preferences), by name without `${}`. They win over the built-in ones.
    pub vars: BTreeMap<String, String>,
    /// Designators whose 3D bodies are not drawn: the parts that are Do Not Place or Not in BOM in the
    /// active variant of the board's project (set by the app per board; see `Project::unmounted_3d_designators`).
    pub hidden: Vec<String>,
    /// Set by the UI: a model that is still being read is skipped ("not ready yet") instead of waited for,
    /// and the caller is redrawn when it is ready. Not part of the fingerprint (the caches that depend on
    /// it also include `models_generation`).
    pub nonblocking: bool,
}

impl ModelContext {
    /// A number that changes when the context changes (used in cache keys).
    pub fn fingerprint(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.project_dir.hash(&mut h);
        self.library_dir.hash(&mut h);
        active_library_dir().hash(&mut h);
        self.vars.hash(&mut h);
        self.hidden.hash(&mut h);
        h.finish()
    }
}

/// A model path that was found and can be loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub file: PathBuf,
    /// Set when the file used is not the one the reference named (e.g. `.wrl` for a `.step`).
    pub note: Option<String>,
}

/// The `${KICADn_3DMODEL_DIR}` family and `${KISYS3DMOD}`: the folder of the stock 3D models.
fn stock_models_dir(var: &str) -> Option<PathBuf> {
    if let Ok(v) = std::env::var(var) {
        if !v.is_empty() {
            return Some(PathBuf::from(v));
        }
    }
    shared_dir().map(|d| d.join("3dmodels")).filter(|p| p.exists())
}

fn is_kicad_models_var(name: &str) -> bool {
    name == "KISYS3DMOD"
        || name
            .strip_prefix("KICAD")
            .and_then(|r| r.strip_suffix("_3DMODEL_DIR"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The folder of the library the session has open (set by the app each frame). `${LIB}` falls back to it
/// when a context does not name a library folder, so a footprint shown by an editor or a preview still
/// resolves its models.
static ACTIVE_LIBRARY: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Sets (or clears) the folder of the active library, the fallback of `${LIB}`.
pub fn set_active_library_dir(dir: Option<PathBuf>) {
    if let Ok(mut g) = ACTIVE_LIBRARY.lock() {
        *g = dir.filter(|d| !d.as_os_str().is_empty());
    }
}

/// The folder of the active library (see `set_active_library_dir`).
pub fn active_library_dir() -> Option<PathBuf> {
    ACTIVE_LIBRARY.lock().ok().and_then(|g| g.clone())
}

/// The value of a `${name}` variable, or None when it is not known.
fn variable_value(name: &str, ctx: &ModelContext) -> Option<String> {
    if let Some(v) = ctx.vars.get(name) {
        return Some(v.clone());
    }
    if name == "KIPRJMOD" {
        return ctx.project_dir.as_ref().map(|p| p.display().to_string());
    }
    if name == "LIB" {
        return ctx.library_dir.clone().or_else(active_library_dir).map(|p| p.display().to_string());
    }
    if is_kicad_models_var(name) {
        return stock_models_dir(name).map(|p| p.display().to_string());
    }
    std::env::var(name).ok()
}

/// Replaces every `${NAME}` in `text`. Unknown or unclosed variables are errors, with the name.
pub fn expand_vars(text: &str, ctx: &ModelContext) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let end = after.find('}').ok_or_else(|| format!("unclosed '${{' in '{text}'"))?;
        let name = &after[..end];
        let value = variable_value(name, ctx)
            .ok_or_else(|| format!("unknown variable ${{{name}}}: define it in Preferences (model variables) or set it in the environment"))?;
        out.push_str(&value);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Lower-cased file name of a path ("" when there is none).
fn lower_name(p: &Path) -> String {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// True for the formats `load_model` reads.
pub fn is_loadable(p: &Path) -> bool {
    let n = lower_name(p);
    [".stl", ".obj", ".wrl", ".vrml", ".wrl.gz", ".vrml.gz", ".step", ".stp"]
        .iter()
        .any(|e| n.ends_with(e))
}

/// True for STEP files (read by `load_step`).
pub fn is_step(p: &Path) -> bool {
    let n = lower_name(p);
    n.ends_with(".step") || n.ends_with(".stp")
}

/// Other files that may stand for `p`: the VRML twin of a STEP model and back.
fn alternates(p: &Path) -> Vec<PathBuf> {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let lower = name.to_ascii_lowercase();
    let stem_of = |suffixes: &[&str]| -> Option<String> {
        suffixes
            .iter()
            .find_map(|s| lower.strip_suffix(s).map(|_| name[..name.len() - s.len()].to_string()))
    };
    let mut out = Vec::new();
    if is_step(p) {
        if let Some(stem) = stem_of(&[".step", ".stp"]) {
            out.push(p.with_file_name(format!("{stem}.wrl")));
            out.push(p.with_file_name(format!("{stem}.wrl.gz")));
        }
    } else if let Some(stem) = stem_of(&[".wrl.gz", ".wrl", ".vrml"]) {
        out.push(p.with_file_name(format!("{stem}.step")));
        out.push(p.with_file_name(format!("{stem}.stp")));
    }
    out
}

/// Finds the file a model reference names. `path` may use variables and may be relative (project
/// folder, then library folder). The first existing, loadable file among the reference and its
/// alternates wins. Errors say what was tried.
pub fn resolve(path: &str, ctx: &ModelContext) -> Result<Resolved, String> {
    let expanded = expand_vars(path.trim(), ctx)?;
    if expanded.is_empty() {
        return Err("the model path is empty".into());
    }
    let given = PathBuf::from(&expanded);
    let bases: Vec<PathBuf> = if given.is_absolute() {
        vec![]
    } else {
        ctx.project_dir.iter().chain(ctx.library_dir.iter()).cloned().collect()
    };
    let starts: Vec<PathBuf> = if bases.is_empty() {
        vec![given.clone()]
    } else {
        bases.iter().map(|b| b.join(&given)).collect()
    };
    let mut tried: Vec<String> = Vec::new();
    for start in &starts {
        let mut cands = vec![start.clone()];
        cands.extend(alternates(start));
        for (k, c) in cands.iter().enumerate() {
            if !c.is_file() {
                tried.push(format!("{} (missing)", c.display()));
                continue;
            }
            if is_loadable(c) {
                let note = (k > 0).then(|| format!("used {} instead of {} (the reference is not readable)", c.display(), start.display()));
                return Ok(Resolved { file: c.clone(), note });
            }
            tried.push(format!("{} (not a readable format)", c.display()));
        }
    }
    Err(format!("model file not found; tried: {}", tried.join(", ")))
}

/// Scales a VRML mesh to millimetres. Its axes are left as they are: VRML is y up, and KiCad's footprint
/// rotation (`rotate (xyz -90 0 0)` on VRML models) turns it up, as KiCad itself does. Turning it here
/// as well would turn it twice.
fn vrml_to_kicad(m: &mut Mesh) {
    for p in m.positions.iter_mut() {
        *p = p.map(|v| v * VRML_UNIT_MM);
    }
}

/// Tessellation tolerance of STEP models, mm (a hundredth of a millimetre).
pub const STEP_TOL_MM: f64 = 0.01;

/// Reads a STEP file: its meshes (mm, the file's own axes) and the warnings of the reader (skipped
/// faces, missing units, ...).
pub fn load_step(file: &Path) -> Result<(Vec<Mesh>, Vec<String>), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let imp = crate::interop::step::load(&text, STEP_TOL_MM)?;
    if imp.value.iter().all(|m| m.indices.is_empty()) {
        let why = imp.warnings.first().map(|w| format!(": {w}")).unwrap_or_default();
        return Err(format!("{} has no geometry that could be read{why}", file.display()));
    }
    Ok((imp.value, imp.warnings))
}

/// Reads a model file into meshes in the KiCad library frame (mm, z up, see the module notes).
pub fn load_model(file: &Path) -> Result<Vec<Mesh>, String> {
    if is_step(file) {
        return load_step(file).map(|(meshes, _)| meshes);
    }
    let n = lower_name(file);
    if n.ends_with(".wrl") || n.ends_with(".vrml") || n.ends_with(".wrl.gz") || n.ends_with(".vrml.gz") {
        let mut meshes = super::load::load_file(file)?;
        for m in meshes.iter_mut() {
            vrml_to_kicad(m);
        }
        return Ok(meshes);
    }
    super::load::load_file(file)
}

// ---------------------------------------------------------------- loading and caching
//
// Models are read on worker threads (one per file, deduplicated), so the UI thread never waits for a
// STEP tessellation. A finished model is kept in memory for the session, and its meshes go to the disk
// cache (`model_cache`), which the next start reads instead of tessellating again. Callers either poll
// (`poll_cached`, `load_ctx` with `nonblocking`: "not ready yet", and the repaint hook is called when a
// model is ready) or wait (`load_cached`: exports, the DRC, MCP tools).

/// A model file's stamp: modification time and size. A changed stamp makes a cached entry stale.
type Stamp = (SystemTime, u64);

enum Slot {
    Loading,
    Ready { stamp: Stamp, meshes: Arc<Vec<Mesh>> },
    Failed { stamp: Stamp, err: String },
}

/// The state of a model for a polling caller.
#[derive(Clone, Debug)]
pub enum Polled {
    Ready(Arc<Vec<Mesh>>),
    /// Being read on a worker thread; the repaint hook is called when it is ready.
    Pending,
    Failed(String),
}

/// Shared model store: slots per file, a counter that moves whenever a model finishes loading, and the
/// disk cache folder (None: no disk cache). A model read in sidecar mode (`sidecar`) keeps its meshes next
/// to the file (see `sidecar`); the disk cache is then only a fallback for a folder that cannot be written.
pub struct Loader {
    slots: Mutex<HashMap<PathBuf, Slot>>,
    done: Condvar,
    cache_dir: Option<PathBuf>,
    generation: AtomicU64,
    /// Worker jobs started (for tests: a second request for a file in progress starts none).
    started: AtomicU64,
    /// Tessellations done, i.e. reads of a model file that were not served from a sidecar or cache (tests).
    builds: AtomicU64,
}

type RepaintHook = Arc<dyn Fn() + Send + Sync>;
static REPAINT: Mutex<Option<RepaintHook>> = Mutex::new(None);

/// Sets the function called (from a worker thread) when a model finishes loading: the app passes
/// `ctx.request_repaint`, so the views redraw with the model.
pub fn set_repaint_hook(f: impl Fn() + Send + Sync + 'static) {
    if let Ok(mut h) = REPAINT.lock() {
        *h = Some(Arc::new(f));
    }
}

fn call_repaint_hook() {
    let hook = REPAINT.lock().ok().and_then(|h| h.clone());
    if let Some(f) = hook {
        f();
    }
}

impl Loader {
    /// A loader with the given disk cache folder (None: memory only).
    pub fn new(cache_dir: Option<PathBuf>) -> Arc<Loader> {
        Arc::new(Loader {
            slots: Mutex::new(HashMap::new()),
            done: Condvar::new(),
            cache_dir,
            generation: AtomicU64::new(0),
            started: AtomicU64::new(0),
            builds: AtomicU64::new(0),
        })
    }

    /// Moves whenever a model finishes loading (Ready or Failed).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Worker jobs started so far.
    pub fn jobs_started(&self) -> u64 {
        self.started.load(Ordering::SeqCst)
    }

    /// Tessellations done so far (not counting reads from a sidecar or the disk cache).
    pub fn builds(&self) -> u64 {
        self.builds.load(Ordering::SeqCst)
    }

    /// True while a model is being read.
    pub fn pending(&self) -> bool {
        self.slots.lock().map(|s| s.values().any(|v| matches!(v, Slot::Loading))).unwrap_or(false)
    }

    /// Non-blocking: the model when it is loaded, Pending while it is read (a read is started when none is
    /// in progress and the entry is missing or stale), Failed with the reason.
    pub fn poll(self: &Arc<Self>, file: &Path) -> Polled {
        self.poll_in(file, false)
    }

    /// `poll` in sidecar mode when `sidecar` is set (a model of a library or project library).
    pub fn poll_in(self: &Arc<Self>, file: &Path, sidecar: bool) -> Polled {
        let stamp = match stamp_of(file) {
            Ok(s) => s,
            Err(e) => return Polled::Failed(e),
        };
        let Ok(mut slots) = self.slots.lock() else {
            return Polled::Failed("model store unavailable".into());
        };
        match slots.get(file) {
            Some(Slot::Ready { stamp: s, meshes }) if *s == stamp => return Polled::Ready(meshes.clone()),
            Some(Slot::Failed { stamp: s, err }) if *s == stamp => return Polled::Failed(err.clone()),
            Some(Slot::Loading) => return Polled::Pending,
            _ => {}
        }
        slots.insert(file.to_path_buf(), Slot::Loading);
        drop(slots);
        self.spawn(file.to_path_buf(), stamp, sidecar);
        Polled::Pending
    }

    /// Blocking: waits for a model in progress, or reads it on this thread. Errors say what failed.
    pub fn blocking(self: &Arc<Self>, file: &Path) -> Result<Arc<Vec<Mesh>>, String> {
        self.blocking_in(file, false)
    }

    /// `blocking` in sidecar mode when `sidecar` is set.
    pub fn blocking_in(self: &Arc<Self>, file: &Path, sidecar: bool) -> Result<Arc<Vec<Mesh>>, String> {
        let stamp = stamp_of(file)?;
        let mut slots = self.slots.lock().map_err(|_| "model store unavailable".to_string())?;
        loop {
            match slots.get(file) {
                Some(Slot::Ready { stamp: s, meshes }) if *s == stamp => return Ok(meshes.clone()),
                Some(Slot::Failed { stamp: s, err }) if *s == stamp => return Err(err.clone()),
                Some(Slot::Loading) => {
                    slots = self.done.wait(slots).map_err(|_| "model store unavailable".to_string())?;
                }
                _ => break,
            }
        }
        slots.insert(file.to_path_buf(), Slot::Loading);
        drop(slots);
        self.started.fetch_add(1, Ordering::SeqCst);
        let res = guarded_build(self, file, stamp, sidecar);
        self.finish(file, stamp, res)
    }

    /// Starts a worker thread that reads `file` (the caller has marked it Loading).
    fn spawn(self: &Arc<Self>, file: PathBuf, stamp: Stamp, sidecar: bool) {
        self.started.fetch_add(1, Ordering::SeqCst);
        let me = self.clone();
        let for_thread = file.clone();
        let spawned = std::thread::Builder::new().name("pcbcraft-model".into()).spawn(move || {
            let res = guarded_build(&me, &for_thread, stamp, sidecar);
            let _ = me.finish(&for_thread, stamp, res);
        });
        if let Err(e) = spawned {
            let _ = self.finish(&file, stamp, Err(format!("cannot start a model thread: {e}")));
        }
    }

    /// Stores the result of a read and wakes the waiters, then calls the repaint hook. Returns the stored
    /// meshes (the same allocation every later caller gets).
    fn finish(&self, file: &Path, stamp: Stamp, res: Result<Vec<Mesh>, String>) -> Result<Arc<Vec<Mesh>>, String> {
        let stored = match res {
            Ok(meshes) => Ok(Arc::new(meshes)),
            Err(err) => Err(err),
        };
        if let Ok(mut slots) = self.slots.lock() {
            let slot = match &stored {
                Ok(m) => Slot::Ready { stamp, meshes: m.clone() },
                Err(err) => Slot::Failed { stamp, err: err.clone() },
            };
            slots.insert(file.to_path_buf(), slot);
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.done.notify_all();
        call_repaint_hook();
        stored
    }

    /// The meshes of a model in sidecar mode: its sidecar when it matches the file; else the disk cache
    /// entry (a folder that cannot be written); else the file is tessellated, and the sidecar is written
    /// (with the disk cache as the fallback when that fails).
    fn build_sidecar(&self, file: &Path, stamp: Stamp) -> Result<Vec<Mesh>, String> {
        let bytes = std::fs::read(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        if let Some(meshes) = sidecar::read_matching(file, &bytes, stamp.0) {
            return Ok(meshes);
        }
        let key = os_cache_key(file, stamp);
        if let Some(dir) = self.cache_dir.as_deref() {
            if let Some(meshes) = model_cache::read(dir, &key) {
                return Ok(meshes);
            }
        }
        self.builds.fetch_add(1, Ordering::SeqCst);
        let meshes = load_model(file)?;
        if sidecar::write(file, &bytes, stamp.0, &meshes).is_err() {
            // A read-only folder: the OS cache serves the next session, silently.
            if let Some(dir) = self.cache_dir.as_deref() {
                let _ = model_cache::write(dir, &key, &meshes);
            }
        }
        Ok(meshes)
    }

    /// The meshes of a model in the default mode: the OS disk cache, else the file (then the cache is written).
    fn build_cached(&self, file: &Path, stamp: Stamp) -> Result<Vec<Mesh>, String> {
        let key = os_cache_key(file, stamp);
        if let Some(dir) = self.cache_dir.as_deref() {
            if let Some(meshes) = model_cache::read(dir, &key) {
                return Ok(meshes);
            }
        }
        self.builds.fetch_add(1, Ordering::SeqCst);
        let meshes = load_model(file)?;
        if let Some(dir) = self.cache_dir.as_deref() {
            // A cache that cannot be written only costs time next session.
            let _ = model_cache::write(dir, &key, &meshes);
        }
        Ok(meshes)
    }
}

/// The key of a model's entry in the OS disk cache (the canonical path, size, time and versions).
fn os_cache_key(file: &Path, stamp: Stamp) -> String {
    let key = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    model_cache::key_text(&key, stamp.1, stamp.0, crate::interop::step::TESS_VERSION)
}

/// The modification time and size of a model file.
fn stamp_of(file: &Path) -> Result<Stamp, String> {
    let m = std::fs::metadata(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let mtime = m.modified().map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    Ok((mtime, m.len()))
}

/// Reads a model: a sidecar or the disk cache first, else the file. A panic in the reader becomes an
/// error, so no caller waits forever.
fn guarded_build(loader: &Loader, file: &Path, stamp: Stamp, sidecar: bool) -> Result<Vec<Mesh>, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if sidecar {
            loader.build_sidecar(file, stamp)
        } else {
            loader.build_cached(file, stamp)
        }
    }))
    .unwrap_or_else(|_| Err(format!("reading {} failed", file.display())))
}

/// The app-wide model store (disk cache from `model_cache::default_dir`).
pub fn loader() -> &'static Arc<Loader> {
    static LOADER: OnceLock<Arc<Loader>> = OnceLock::new();
    LOADER.get_or_init(|| Loader::new(model_cache::default_dir()))
}

/// Non-blocking read of a model through the app-wide store, see `Loader::poll`.
pub fn poll_cached(file: &Path) -> Polled {
    loader().poll(file)
}

/// True when `file` is a model of a library (inside `ctx.library_dir`) or of a project's library (inside
/// `<project>/Libs`): such a model keeps its meshes in a sidecar file (see `sidecar`).
pub fn is_library_model(file: &Path, ctx: &ModelContext) -> bool {
    let inside = |dir: &Path| {
        file.starts_with(dir)
            || std::fs::canonicalize(file)
                .ok()
                .zip(std::fs::canonicalize(dir).ok())
                .is_some_and(|(f, d)| f.starts_with(d))
    };
    ctx.library_dir.as_deref().is_some_and(inside) || ctx.project_dir.as_ref().is_some_and(|p| inside(&p.join("Libs")))
}

/// `load_model` through the app-wide store, waiting for the result: an unchanged file is read once per
/// session (and once per tessellator version from the disk cache).
pub fn load_cached(file: &Path) -> Result<Arc<Vec<Mesh>>, String> {
    loader().blocking(file)
}

/// The models of a reference for a caller that may or may not wait (`ModelContext::nonblocking`):
/// Ok(Some) when loaded, Ok(None) while it is being read (only when non-blocking), Err with the reason.
pub fn load_ctx(file: &Path, ctx: &ModelContext) -> Result<Option<Arc<Vec<Mesh>>>, String> {
    let sidecar = is_library_model(file, ctx);
    if ctx.nonblocking {
        match loader().poll_in(file, sidecar) {
            Polled::Ready(m) => Ok(Some(m)),
            Polled::Pending => Ok(None),
            Polled::Failed(e) => Err(e),
        }
    } else {
        loader().blocking_in(file, sidecar).map(Some)
    }
}

/// Moves whenever any model finishes loading. Views include it in their cache keys, so they rebuild
/// once a model they skipped is ready.
pub fn models_generation() -> u64 {
    loader().generation()
}

/// True while a model is being read on a worker thread (the screenshot waits for it).
pub fn models_pending() -> bool {
    loader().pending()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft_modelpaths_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A unit cube as VRML 2.0 (hand-written, 12 triangles), in VRML units.
    const CUBE_WRL: &str = "#VRML V2.0 utf8\n\
        Shape { appearance Appearance { material Material { diffuseColor 0.5 0.5 0.5 } }\n\
          geometry IndexedFaceSet { coord Coordinate { point [ 0 0 0, 1 0 0, 1 1 0, 0 1 0, 0 0 1, 1 0 1, 1 1 1, 0 1 1 ] }\n\
          coordIndex [ 0 2 1 -1 0 3 2 -1 4 5 6 -1 4 6 7 -1 0 1 5 -1 0 5 4 -1 ] } }\n";

    fn ctx_with(dir: &Path) -> ModelContext {
        ModelContext {
            project_dir: Some(dir.to_path_buf()),
            ..Default::default()
        }
    }

    #[test]
    fn expands_user_and_project_variables() {
        let mut ctx = ModelContext {
            project_dir: Some(PathBuf::from("/work/proj")),
            ..Default::default()
        };
        ctx.vars.insert("MY3D".into(), "/parts/3d".into());
        assert_eq!(expand_vars("${KIPRJMOD}/a.wrl", &ctx).unwrap(), "/work/proj/a.wrl");
        assert_eq!(expand_vars("${MY3D}/R.stp", &ctx).unwrap(), "/parts/3d/R.stp");
        assert_eq!(expand_vars("plain/path.stl", &ctx).unwrap(), "plain/path.stl");
        // Two variables in one path.
        assert_eq!(expand_vars("${MY3D}/${MY3D}.x", &ctx).unwrap(), "/parts/3d//parts/3d.x");
    }

    #[test]
    fn expands_kicad_variables_and_lets_the_user_override_them() {
        let mut ctx = ModelContext::default();
        // Set one of the stock names directly in the user map: it must win over the built-in lookup.
        ctx.vars.insert("KICAD8_3DMODEL_DIR".into(), "/stock/models".into());
        assert_eq!(
            expand_vars("${KICAD8_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.wrl", &ctx).unwrap(),
            "/stock/models/Resistor_SMD.3dshapes/R_0603_1608Metric.wrl"
        );
        // KIPRJMOD without a project folder is unknown.
        assert!(expand_vars("${KIPRJMOD}/x", &ctx).unwrap_err().contains("KIPRJMOD"));
        // Any KiCad version number is recognised by the pattern.
        assert!(is_kicad_models_var("KICAD9_3DMODEL_DIR"));
        assert!(is_kicad_models_var("KICAD10_3DMODEL_DIR"));
        assert!(is_kicad_models_var("KISYS3DMOD"));
        assert!(!is_kicad_models_var("KICAD_3DMODEL_DIR"));
        assert!(!is_kicad_models_var("KICADX_3DMODEL_DIR"));
    }

    #[test]
    fn unknown_and_unclosed_variables_are_errors() {
        let ctx = ModelContext::default();
        let e = expand_vars("${NO_SUCH_VARIABLE_PCBCRAFT}/a.wrl", &ctx).unwrap_err();
        assert!(e.contains("NO_SUCH_VARIABLE_PCBCRAFT"), "{e}");
        assert!(expand_vars("${KIPRJMOD/a.wrl", &ctx).unwrap_err().contains("unclosed"));
    }

    #[test]
    fn resolve_prefers_the_named_file_and_falls_back_to_the_vrml_twin() {
        let dir = temp_dir("twin");
        std::fs::write(dir.join("R.wrl"), CUBE_WRL).unwrap();
        std::fs::write(dir.join("S.step"), b"ISO-10303-21;").unwrap();
        std::fs::write(dir.join("S.wrl"), CUBE_WRL).unwrap();
        let ctx = ctx_with(&dir);
        // A readable .step is used as it is.
        let r = resolve("S.step", &ctx).unwrap();
        assert_eq!(r.file, dir.join("S.step"));
        assert!(r.note.is_none());
        // A .step that is missing, with a .wrl twin: the twin is used.
        let r = resolve("${KIPRJMOD}/R.step", &ctx).unwrap();
        assert_eq!(r.file, dir.join("R.wrl"));
        // The named file itself needs no note.
        let r = resolve("R.wrl", &ctx).unwrap();
        assert_eq!(r.file, dir.join("R.wrl"));
        assert!(r.note.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_reports_step_only_and_missing_files() {
        let dir = temp_dir("step");
        std::fs::write(dir.join("Only.step"), b"ISO-10303-21;").unwrap();
        let ctx = ctx_with(&dir);
        let r = resolve("Only.step", &ctx).unwrap();
        assert_eq!(r.file, dir.join("Only.step"));
        let e = resolve("Missing.wrl", &ctx).unwrap_err();
        assert!(e.contains("not found") && e.contains("Missing.wrl"), "{e}");
        assert!(resolve("", &ctx).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_paths_use_the_project_then_the_library_folder() {
        let proj = temp_dir("proj");
        let lib = temp_dir("lib");
        std::fs::create_dir_all(lib.join("3d")).unwrap();
        std::fs::write(lib.join("3d/Cube.stl"), b"x").unwrap();
        let ctx = ModelContext {
            project_dir: Some(proj.clone()),
            library_dir: Some(lib.clone()),
            ..Default::default()
        };
        assert_eq!(resolve("3d/Cube.stl", &ctx).unwrap().file, lib.join("3d/Cube.stl"));
        // A project copy wins over the library copy.
        std::fs::create_dir_all(proj.join("3d")).unwrap();
        std::fs::write(proj.join("3d/Cube.stl"), b"x").unwrap();
        assert_eq!(resolve("3d/Cube.stl", &ctx).unwrap().file, proj.join("3d/Cube.stl"));
        let _ = std::fs::remove_dir_all(&proj);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn vrml_coordinates_are_scaled_to_mm_and_keep_their_axes() {
        // VRML units are 0.1 inch: a point at VRML (0, 1, 0) is (0, 2.54, 0) mm, the axes are not turned.
        let dir = temp_dir("units");
        let file = dir.join("pt.wrl");
        std::fs::write(
            &file,
            "#VRML V2.0 utf8\nShape { geometry IndexedFaceSet { coord Coordinate { point [0 1 0, 1 1 0, 0 1 1] } coordIndex [0 1 2 -1] } }\n",
        )
        .unwrap();
        let meshes = load_model(&file).unwrap();
        assert_eq!(meshes.len(), 1);
        let p = meshes[0].positions[0];
        assert!((p[1] - 2.54).abs() < 1e-5 && p[0].abs() < 1e-6 && p[2].abs() < 1e-6, "{p:?}");
        let p = meshes[0].positions[2];
        assert!((p[1] - 2.54).abs() < 1e-5 && (p[2] - 2.54).abs() < 1e-5, "{p:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stl_is_taken_as_millimetres() {
        let dir = temp_dir("stlunits");
        let file = dir.join("tri.stl");
        let text = "solid t\n facet normal 0 0 1\n outer loop\n vertex 0 0 0\n vertex 2 0 0\n vertex 0 2 0\n endloop\n endfacet\nendsolid t\n";
        std::fs::write(&file, text).unwrap();
        let meshes = load_model(&file).unwrap();
        assert_eq!(meshes[0].positions[1], [2.0, 0.0, 0.0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gzipped_vrml_loads_like_plain_vrml() {
        // A .wrl.gz made by hand: gzip header, one stored deflate block, CRC-32 and size.
        let dir = temp_dir("gz");
        let text = CUBE_WRL.as_bytes();
        let n = text.len() as u16;
        let mut gz = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 0x01];
        gz.extend_from_slice(&n.to_le_bytes());
        gz.extend_from_slice(&(!n).to_le_bytes());
        gz.extend_from_slice(text);
        gz.extend_from_slice(&crate::util::zip::crc32(text).to_le_bytes());
        gz.extend_from_slice(&(text.len() as u32).to_le_bytes());
        let file = dir.join("Cube.wrl.gz");
        std::fs::write(&file, &gz).unwrap();
        let meshes = load_model(&file).unwrap();
        assert_eq!(meshes.len(), 1);
        assert_eq!(meshes[0].triangle_count(), 6);
        // Resolution finds the .wrl.gz as a loadable model too.
        let r = resolve("Cube.wrl.gz", &ctx_with(&dir)).unwrap();
        assert_eq!(r.file, file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vrml_1_is_refused_with_a_reason() {
        let dir = temp_dir("v1");
        let file = dir.join("old.wrl");
        std::fs::write(&file, "#VRML V1.0 ascii\nSeparator { }\n").unwrap();
        let e = load_model(&file).unwrap_err();
        assert!(e.contains("VRML 1.0"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_reloads_when_the_file_changes() {
        let dir = temp_dir("cache");
        let file = dir.join("c.stl");
        let one = "solid a\n facet normal 0 0 1\n outer loop\n vertex 0 0 0\n vertex 1 0 0\n vertex 0 1 0\n endloop\n endfacet\nendsolid a\n";
        let two = "solid b\n facet normal 0 0 1\n outer loop\n vertex 0 0 0\n vertex 5 0 0\n vertex 0 1 0\n endloop\n endfacet\nendsolid b\n";
        std::fs::write(&file, one).unwrap();
        let a = load_cached(&file).unwrap();
        let b = load_cached(&file).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "same file and time must come from the cache");
        std::fs::write(&file, two).unwrap();
        let f = std::fs::File::options().write(true).open(&file).unwrap();
        f.set_modified(SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
        let c = load_cached(&file).unwrap();
        assert_eq!(c[0].positions[1], [5.0, 0.0, 0.0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const ONE_TRI_STL: &str = "solid a\n facet normal 0 0 1\n outer loop\n vertex 0 0 0\n vertex 1 0 0\n vertex 0 1 0\n endloop\n endfacet\nendsolid a\n";

    /// Polls `file` on `loader` until it is ready (bounded), returning its meshes.
    fn wait_ready(loader: &Arc<Loader>, file: &Path) -> Arc<Vec<Mesh>> {
        for _ in 0..5000 {
            match loader.poll(file) {
                Polled::Ready(m) => return m,
                Polled::Failed(e) => panic!("load failed: {e}"),
                Polled::Pending => std::thread::sleep(std::time::Duration::from_millis(2)),
            }
        }
        panic!("the model was not ready in time");
    }

    #[test]
    fn a_background_request_becomes_ready_and_bumps_the_generation() {
        let dir = temp_dir("bg");
        let file = dir.join("bg.stl");
        std::fs::write(&file, ONE_TRI_STL).unwrap();
        let loader = Loader::new(None);
        let before = loader.generation();
        // The first poll never reads on this thread: it starts a worker and reports Pending.
        assert!(matches!(loader.poll(&file), Polled::Pending));
        let meshes = wait_ready(&loader, &file);
        assert_eq!(meshes[0].triangle_count(), 1);
        assert!(loader.generation() > before, "a finished model moves the generation");
        assert!(!loader.pending());
        // Ready models are answered without another read.
        let started = loader.jobs_started();
        assert!(matches!(loader.poll(&file), Polled::Ready(_)));
        assert_eq!(loader.jobs_started(), started);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_request_for_a_file_in_progress_starts_no_second_read() {
        let dir = temp_dir("dedupe");
        let file = dir.join("d.stl");
        std::fs::write(&file, ONE_TRI_STL).unwrap();
        let loader = Loader::new(None);
        let _ = loader.poll(&file);
        let _ = loader.poll(&file);
        let _ = loader.poll(&file);
        assert_eq!(loader.jobs_started(), 1, "one read for one file");
        wait_ready(&loader, &file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_fails_without_a_read() {
        let loader = Loader::new(None);
        let missing = std::env::temp_dir().join("pcbcraft_no_such_model_file.stl");
        assert!(matches!(loader.poll(&missing), Polled::Failed(_)));
        assert!(loader.blocking(&missing).is_err());
        assert_eq!(loader.jobs_started(), 0);
    }

    #[test]
    fn the_disk_cache_serves_the_next_session_and_a_changed_file_is_read_again() {
        let dir = temp_dir("disk");
        let cache = dir.join("cache");
        let file = dir.join("c.stl");
        std::fs::write(&file, ONE_TRI_STL).unwrap();
        // First session: the model is read from the file and written to the cache.
        let first = Loader::new(Some(cache.clone()));
        let from_file = wait_ready(&first, &file);
        assert_eq!(from_file[0].triangle_count(), 1);
        // A second session finds the entry under the key of the file's stamp.
        let md = std::fs::metadata(&file).unwrap();
        let key = model_cache::key_text(
            &std::fs::canonicalize(&file).unwrap(),
            md.len(),
            md.modified().unwrap(),
            crate::interop::step::TESS_VERSION,
        );
        let marker = Mesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            color: [1, 2, 3, 4],
        };
        model_cache::write(&cache, &key, &[marker.clone(), marker.clone()]).unwrap();
        let second = Loader::new(Some(cache.clone()));
        let from_cache = second.blocking(&file).unwrap();
        assert_eq!(from_cache.len(), 2, "served from the disk cache, not the file");
        assert_eq!(from_cache[0].color, [1, 2, 3, 4]);
        // A changed file (new modification time) is not served from the old entry.
        let f = std::fs::File::options().write(true).open(&file).unwrap();
        f.set_modified(SystemTime::now() + std::time::Duration::from_secs(120)).unwrap();
        drop(f);
        let third = Loader::new(Some(cache.clone()));
        let reread = third.blocking(&file).unwrap();
        assert_eq!(reread.len(), 1, "read from the file again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_disk_entry_is_rebuilt_from_the_file() {
        let dir = temp_dir("corrupt");
        let cache = dir.join("cache");
        let file = dir.join("k.stl");
        std::fs::write(&file, ONE_TRI_STL).unwrap();
        let md = std::fs::metadata(&file).unwrap();
        let key = model_cache::key_text(
            &std::fs::canonicalize(&file).unwrap(),
            md.len(),
            md.modified().unwrap(),
            crate::interop::step::TESS_VERSION,
        );
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join(model_cache::file_name(&key)), b"garbage").unwrap();
        let loader = Loader::new(Some(cache.clone()));
        let meshes = loader.blocking(&file).unwrap();
        assert_eq!(meshes[0].triangle_count(), 1);
        // The rebuilt entry replaced the garbage.
        assert!(model_cache::read(&cache, &key).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
