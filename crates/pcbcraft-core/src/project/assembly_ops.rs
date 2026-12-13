//! Assembly documents: a list of 3D items placed around a board. Each item is a board
//! of this workspace (its assembly meshes), a 3D model file, or the first board of another project
//! file (shown in 3D only). `AssemblyScene` builds the combined scene (one list of named meshes in
//! assembly coordinates, mm, z up) and keeps the caches. It is drawn by the GL view: board view 1
//! of a PCB and the central view of the assembly document.

#[cfg(test)]
use crate::mesh3d::build::assembly_named;
use crate::mesh3d::build::NamedMesh;
#[cfg(test)]
use crate::mesh3d::load::load_file;
use crate::mesh3d::model_paths::ModelContext;
use crate::mesh3d::Mesh;
use crate::model::*;
use crate::units::Nm;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// Name suffix of new assembly documents ("DemoBoard.AsmDoc").
pub const ASM_EXT: &str = "AsmDoc";

type V3 = [f32; 3];
type M3 = [[f32; 3]; 3];
/// Modification time as (seconds, nanoseconds) since the epoch; None when the file is missing.
type Stamp = Option<(u64, u32)>;

// ---------------------------------------------------------------- items

/// Item of `name` placed at the origin, not rotated, visible.
pub fn new_item(name: impl Into<String>, source: AssemblySource) -> AssemblyItem {
    AssemblyItem {
        name: name.into(),
        source,
        offset: [Nm::ZERO; 3],
        rot_deg: [0.0; 3],
        color: None,
        visible: true,
        locked: false,
        embedded: None,
    }
}

/// Appends `item`; returns its index.
pub fn add_item(asm: &mut Assembly, item: AssemblyItem) -> usize {
    asm.items.push(item);
    asm.items.len() - 1
}

/// Removes item `i` and returns it.
pub fn remove_item(asm: &mut Assembly, i: usize) -> Result<AssemblyItem, String> {
    if i >= asm.items.len() {
        return Err(format!("No item {i}: the assembly has {} items", asm.items.len()));
    }
    Ok(asm.items.remove(i))
}

/// Fields of an item to change; `None` keeps the current value.
#[derive(Clone, Debug, Default)]
pub struct ItemEdit {
    pub name: Option<String>,
    pub offset: Option<[Nm; 3]>,
    pub rot_deg: Option<[f32; 3]>,
    pub visible: Option<bool>,
}

/// Applies `e` to item `i`. An empty name is refused.
pub fn set_item(asm: &mut Assembly, i: usize, e: ItemEdit) -> Result<(), String> {
    let n = asm.items.len();
    let item = asm.items.get_mut(i).ok_or_else(|| format!("No item {i}: the assembly has {n} items"))?;
    if let Some(name) = e.name {
        if name.trim().is_empty() {
            return Err("An item needs a name".into());
        }
        item.name = name;
    }
    if let Some(o) = e.offset {
        item.offset = o;
    }
    if let Some(r) = e.rot_deg {
        item.rot_deg = r;
    }
    if let Some(v) = e.visible {
        item.visible = v;
    }
    Ok(())
}

/// Name of a board document without its extension ("Sensor_V2.PcbDoc" -> "Sensor_V2").
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// Default item name for a source: the board's name, or the file name without extension.
pub fn default_name(ws: &Workspace, src: &AssemblySource) -> String {
    match src {
        AssemblySource::Board { doc } => doc_by_id(ws, *doc).map_or_else(|| format!("Board {doc}"), |d| stem(&d.name).to_string()),
        AssemblySource::Model { path } | AssemblySource::Project { path } => Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or(path).to_string(),
    }
}

// ---------------------------------------------------------------- workspace lookups

fn doc_by_id(ws: &Workspace, id: u64) -> Option<&Document> {
    ws.projects.iter().flat_map(|p| p.docs.iter()).find(|d| d.id == id)
}

/// Every board document of the workspace: (id, name).
pub fn boards(ws: &Workspace) -> Vec<(u64, String)> {
    ws.projects
        .iter()
        .flat_map(|p| p.docs.iter())
        .filter(|d| matches!(d.kind, DocKind::Pcb(_)))
        .map(|d| (d.id, d.name.clone()))
        .collect()
}

/// The assembly document `id` (None when it is not an assembly).
pub fn assembly(ws: &Workspace, id: u64) -> Option<&Assembly> {
    match &doc_by_id(ws, id)?.kind {
        DocKind::Assembly(a) => Some(a),
        _ => None,
    }
}

/// The first assembly of the board's project whose items include the board. None when there is none.
pub fn assembly_of_board(ws: &Workspace, board: u64) -> Option<u64> {
    let project = ws.projects.iter().find(|p| p.docs.iter().any(|d| d.id == board))?;
    project
        .docs
        .iter()
        .find(|d| match &d.kind {
            DocKind::Assembly(a) => a.items.iter().any(|i| matches!(i.source, AssemblySource::Board { doc } if doc == board)),
            _ => false,
        })
        .map(|d| d.id)
}

/// Adds an assembly document to project `project` and returns its id. With `board`, the assembly
/// starts with that board at the origin; without one, the project's first board is used, and an
/// empty assembly results when the project has no board.
pub fn create_assembly(ws: &mut Workspace, project: usize, name: &str, board: Option<u64>) -> Result<u64, String> {
    let proj = ws.projects.get(project).ok_or_else(|| format!("No project number {project}"))?;
    let first = proj.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).map(|d| d.id);
    let board = match board {
        Some(b) => match doc_by_id(ws, b) {
            Some(d) if matches!(d.kind, DocKind::Pcb(_)) => Some(b),
            Some(_) => return Err(format!("Document {b} is not a board")),
            None => return Err(format!("No document with id {b}")),
        },
        None => first,
    };
    let mut asm = Assembly::default();
    if let Some(b) = board {
        let item_name = default_name(ws, &AssemblySource::Board { doc: b });
        add_item(&mut asm, new_item(item_name, AssemblySource::Board { doc: b }));
    }
    let name = if name.trim().is_empty() {
        format!("{}.{ASM_EXT}", stem(&ws.projects[project].name))
    } else {
        name.to_string()
    };
    let id = ws.next_id;
    ws.next_id += 1;
    ws.projects[project].docs.push(Document {
        id,
        name,
        kind: DocKind::Assembly(Box::new(asm)),
    });
    Ok(id)
}

/// Test fixture: the demo assembly: the demo board, plus the Sensor_V2 board 100 mm to its right. Returns its id,
/// or None when the demo projects are missing.
#[cfg(any(test, feature = "test-support"))]
pub fn demo_assembly(ws: &mut Workspace) -> Option<u64> {
    let demo = ws.projects.iter().position(|p| p.docs.iter().any(|d| d.name == "DemoBoard.PcbDoc"))?;
    let demo_board = ws.projects[demo].docs.iter().find(|d| d.name == "DemoBoard.PcbDoc")?.id;
    let sensor = boards(ws).into_iter().find(|(_, n)| n == "Sensor_V2.PcbDoc")?.0;
    let id = create_assembly(ws, demo, "DemoAssembly.AsmDoc", Some(demo_board)).ok()?;
    let name = default_name(ws, &AssemblySource::Board { doc: sensor });
    let mut item = new_item(name, AssemblySource::Board { doc: sensor });
    item.offset[0] = Nm::from_mm(100.0);
    if let DocKind::Assembly(asm) = &mut doc_mut(ws, id)?.kind {
        add_item(asm, item);
    }
    Some(id)
}

#[cfg(any(test, feature = "test-support"))]
fn doc_mut(ws: &mut Workspace, id: u64) -> Option<&mut Document> {
    ws.projects.iter_mut().flat_map(|p| p.docs.iter_mut()).find(|d| d.id == id)
}

// ---------------------------------------------------------------- transforms and paths

/// Directory that relative model and project paths are read from: the folder of the saved
/// workspace file, or the current folder when the workspace is not saved yet.
pub fn base_dir(ws_path: Option<&Path>) -> PathBuf {
    ws_path
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// A path as typed or pasted: surrounding blanks and quotes removed, a leading `~` replaced by the
/// home folder ("~/Models/case.stl").
pub fn clean_path(path: &str) -> String {
    let t = path.trim().trim_matches(|c| c == '"' || c == '\'').trim();
    if let Some(rest) = t.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return Path::new(&home).join(rest).display().to_string();
        }
    }
    t.to_string()
}

/// The kind of item a file makes: a project for PCBCraft project files, else a 3D model.
pub fn source_for_path(path: &str) -> AssemblySource {
    let p = clean_path(path);
    let ext = Path::new(&p)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(ext.as_str(), "prjpcb" | "dsnwrk" | "json") {
        AssemblySource::Project { path: p }
    } else {
        AssemblySource::Model { path: p }
    }
}

/// File extensions the Add file dialog offers, for models and projects.
pub const MODEL_EXTS: [&str; 7] = ["step", "stp", "stl", "obj", "wrl", "vrml", "gz"];
pub const PROJECT_EXTS: [&str; 3] = ["PrjPcb", "DsnWrk", "json"];

/// `path` as a file: absolute paths stay, relative ones are taken from `base`.
pub fn resolve(base: &Path, path: &str) -> PathBuf {
    let path = clean_path(path);
    let p = Path::new(&path);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// Whether a model path names a STEP file (read by `model_paths::load_step`).
pub fn is_step(path: &str) -> bool {
    matches!(
        Path::new(path).extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
        Some("step") | Some("stp")
    )
}

fn stamp(p: &Path) -> Stamp {
    let t = std::fs::metadata(p).and_then(|m| m.modified()).ok()?;
    let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((d.as_secs(), d.subsec_nanos()))
}

/// Rotation matrix for angles in degrees about x, y, z: applied as X first, then Y, then Z.
pub fn rotation(rot_deg: [f32; 3]) -> M3 {
    let (sx, cx) = rot_deg[0].to_radians().sin_cos();
    let (sy, cy) = rot_deg[1].to_radians().sin_cos();
    let (sz, cz) = rot_deg[2].to_radians().sin_cos();
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mat_mul(&rz, &mat_mul(&ry, &rx))
}

fn mat_mul(a: &M3, b: &M3) -> M3 {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn apply(m: &M3, v: V3) -> V3 {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

/// Rotates then moves a mesh (positions and normals) in place. Mesh units are mm.
pub fn transform_mesh(m: &mut Mesh, offset_mm: V3, rot_deg: V3) {
    let r = rotation(rot_deg);
    for p in &mut m.positions {
        let q = apply(&r, *p);
        *p = [q[0] + offset_mm[0], q[1] + offset_mm[1], q[2] + offset_mm[2]];
    }
    for n in &mut m.normals {
        *n = apply(&r, *n);
    }
}

fn mm3(v: [Nm; 3]) -> V3 {
    [v[0].mm(), v[1].mm(), v[2].mm()]
}

/// Bounds (min, max) of all non-empty meshes, or None when there is no triangle.
pub fn scene_bounds(parts: &[NamedMesh]) -> Option<(V3, V3)> {
    let mut b: Option<(V3, V3)> = None;
    for m in parts.iter().map(|p| &p.mesh).filter(|m| m.triangle_count() > 0) {
        let (lo, hi) = m.bounds();
        b = Some(match b {
            None => (lo, hi),
            Some((a, c)) => (
                [a[0].min(lo[0]), a[1].min(lo[1]), a[2].min(lo[2])],
                [c[0].max(hi[0]), c[1].max(hi[1]), c[2].max(hi[2])],
            ),
        });
    }
    b
}

// ---------------------------------------------------------------- the scene

/// A file read once: its modification stamp, the meshes read and the message of a failed read.
struct Cached {
    stamp: Stamp,
    parts: Vec<NamedMesh>,
    note: Option<String>,
}

/// The combined 3D scene of an assembly, with its caches and the undo history of the document.
/// Board view 1 and the assembly view both keep one of these.
///
/// The meshes are kept in their item's own coordinates and are rebuilt only when what they are made of
/// changes (the items' sources, names, visibility, a board edit, a model file read): moving or turning an
/// item only changes `item_place`, which the GL view applies as a per-part model matrix. So a drag
/// never rebuilds or re-uploads the meshes.
#[derive(Default)]
pub struct AssemblyScene {
    /// Key of what the parts were built from (None = not built yet); the placements are not in it.
    key: Option<u64>,
    /// Meshes of the visible items, each in its item's own coordinates (mm, z up, see `mesh3d`).
    pub parts: Vec<NamedMesh>,
    /// Index of the assembly item each part of `parts` belongs to.
    pub part_item: Vec<usize>,
    /// Bounds of each part in its item's coordinates.
    pub part_bounds: Vec<(V3, V3)>,
    /// Offset (mm) and rotation (degrees about x, y, z) of every item, updated by every `refresh`.
    pub item_place: Vec<(V3, V3)>,
    /// Model files being read on a worker thread (the item names): they appear with a later refresh.
    pub loading: Vec<String>,
    /// Wait for model files instead of reading them on a worker thread (MCP tools, tests).
    pub wait_models: bool,
    /// Messages of the last build: unreadable files, STEP placeholders, boards not found.
    pub notes: Vec<String>,
    projects: HashMap<PathBuf, Cached>,
    /// Decoded embedded snapshots by their key (`AssemblySnapshot::key`).
    snapshots: HashMap<u64, Vec<NamedMesh>>,
    /// Snapshots decoded so far (for the tests).
    decoded: usize,
    /// Item of each part of the last `build` (copied to `part_item` by `refresh`).
    built_items: Vec<usize>,
    /// The view's selection, tool and measurements (the shared 3D tools).
    pub tools: crate::project::tools3d::ToolState,
    /// Earlier states of the assembly, for undo; `redo` holds what undo took back.
    pub undo: Vec<Assembly>,
    pub redo: Vec<Assembly>,
    /// The last frame changed the assembly: the next change continues the same undo step.
    pub edit_run: bool,
    /// The Properties dock changed the assembly this frame (its undo step was noted there).
    pub prop_edit: bool,
    /// A move / rotate drag is held on the canvas: its frames are one undo step, even those that do not
    /// move the item (the step is taken at the gesture's start and closed at the release).
    pub gesture: bool,
}

impl AssemblyScene {
    /// Rebuilds the parts when the assembly, one of its boards (`gen` gives a board's edit counter)
    /// or one of its files changed. Returns true when they were rebuilt.
    /// The placements are copied every time (cheap): a moved or turned item is not rebuilt.
    pub fn refresh(&mut self, ws: &Workspace, asm: &Assembly, base: &Path, gen: &dyn Fn(u64) -> u64, ctx: &dyn Fn(u64) -> ModelContext) -> bool {
        self.set_places(asm);
        let key = key_of(asm, base, gen, ws, ctx);
        // A caller that waits gets the models still being read for the last build.
        if self.key == Some(key) && !(self.wait_models && !self.loading.is_empty()) {
            return false;
        }
        let parts = self.build(ws, asm, base, ctx);
        let items = self.built_items.clone();
        self.set_parts(parts, items);
        // A blocking read moved the models generation during the build: the key of after the build keeps
        // the next frame from building again. A non-blocking build keeps the key of before it: a worker
        // that finished during the build must still bring its model with the next refresh.
        self.key = Some(if self.wait_models { key_of(asm, base, gen, ws, ctx) } else { key });
        true
    }

    /// Copies the items' placements (offset in mm, rotation in degrees).
    pub fn set_places(&mut self, asm: &Assembly) {
        self.item_place = asm.items.iter().map(|i| (mm3(i.offset), i.rot_deg)).collect();
    }

    /// Sets the parts (item coordinates) and the items they belong to, with their bounds.
    pub fn set_parts(&mut self, parts: Vec<NamedMesh>, part_item: Vec<usize>) {
        self.part_bounds = parts
            .iter()
            .map(|p| if p.mesh.positions.is_empty() { ([0.0; 3], [0.0; 3]) } else { p.mesh.bounds() })
            .collect();
        self.parts = parts;
        self.part_item = part_item;
    }

    /// Rotation and offset (mm) of part `i`: world = r · local + t.
    pub fn part_place(&self, i: usize) -> (M3, V3) {
        let (t, rot) = self
            .part_item
            .get(i)
            .and_then(|it| self.item_place.get(*it))
            .copied()
            .unwrap_or(([0.0; 3], [0.0; 3]));
        (rotation(rot), t)
    }

    /// Column-major model matrix of part `i` (for the GL view).
    pub fn part_matrix(&self, i: usize) -> [f32; 16] {
        let (r, t) = self.part_place(i);
        [
            r[0][0], r[1][0], r[2][0], 0.0, r[0][1], r[1][1], r[2][1], 0.0, r[0][2], r[1][2], r[2][2], 0.0, t[0], t[1], t[2], 1.0,
        ]
    }

    /// The parts in assembly coordinates (copies, for the tools that need world meshes: collisions).
    pub fn world_parts(&self) -> Vec<NamedMesh> {
        self.parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut p = p.clone();
                let (r, t) = self.part_place(i);
                for q in &mut p.mesh.positions {
                    let v = apply(&r, *q);
                    *q = [v[0] + t[0], v[1] + t[1], v[2] + t[2]];
                }
                for n in &mut p.mesh.normals {
                    *n = apply(&r, *n);
                }
                p
            })
            .collect()
    }

    /// Key for `BoardMeshes::sync`: never equal to a PCB edit counter, so the two scenes do not mix.
    pub fn sync_key(&self) -> u64 {
        self.key.unwrap_or(0) | (1 << 63)
    }

    /// Builds the combined scene of `asm` from scratch (the caches of files are kept).
    /// The meshes are in each item's own coordinates (see `part_place`).
    pub fn build(&mut self, ws: &Workspace, asm: &Assembly, base: &Path, ctx: &dyn Fn(u64) -> ModelContext) -> Vec<NamedMesh> {
        self.notes.clear();
        self.built_items.clear();
        self.loading.clear();
        let mut out = vec![];
        for (ii, item) in asm.items.iter().enumerate().filter(|(_, i)| i.visible) {
            let mut parts = match &item.source {
                _ if item.embedded.is_some() => self.snapshot_parts(item),
                AssemblySource::Board { doc } => match doc_by_id(ws, *doc) {
                    Some(Document { kind: DocKind::Pcb(p), .. }) => {
                        // The board's model context (`ctx`: its project's folders, the parts not mounted in its
                        // active variant), so the meshes are the ones of its view 3 (shared, `board_cache`).
                        // Bodies still being read come with a later build (the models generation moves).
                        let c = ModelContext {
                            nonblocking: !self.wait_models,
                            ..ctx(*doc)
                        };
                        (*crate::mesh3d::board_cache::board_meshes(p, &c)).clone()
                    }
                    Some(_) => {
                        self.notes.push(format!("{}: document {doc} is not a board", item.name));
                        continue;
                    }
                    None => {
                        self.notes.push(format!("{}: board {doc} is not in the workspace", item.name));
                        continue;
                    }
                },
                AssemblySource::Model { path } => self.model_parts(base, path, &item.name),
                AssemblySource::Project { path } => self.project_parts(base, path, &item.name),
            };
            for p in &mut parts {
                p.name = format!("{} / {}", item.name, p.name);
            }
            self.built_items.extend(std::iter::repeat_n(ii, parts.len()));
            out.extend(parts);
        }
        out
    }

    /// Meshes of a model file through the app-wide model store (`model_paths::loader`): read once on a
    /// worker thread (the UI never waits for a STEP tessellation) and kept in memory and in the disk
    /// cache. While it is read the item has no meshes and is listed in `loading`.
    fn model_parts(&mut self, base: &Path, path: &str, name: &str) -> Vec<NamedMesh> {
        use crate::mesh3d::model_paths::{loader, Polled};
        let full = resolve(base, path);
        if !full.exists() {
            self.notes.push(format!("{name}: cannot read {}: no such file", full.display()));
            return vec![];
        }
        // `load_model` (used by the store) also scales VRML from its 0.1 inch units to mm.
        let polled = if self.wait_models {
            match loader().blocking(&full) {
                Ok(m) => Polled::Ready(m),
                Err(e) => Polled::Failed(e),
            }
        } else {
            loader().poll(&full)
        };
        match polled {
            Polled::Ready(meshes) => meshes
                .iter()
                .filter(|m| !m.indices.is_empty())
                .map(|mesh| NamedMesh {
                    name: name.to_string(),
                    kind: "model",
                    mesh: mesh.clone(),
                })
                .collect(),
            Polled::Pending => {
                self.loading.push(name.to_string());
                vec![]
            }
            Polled::Failed(e) => {
                self.notes.push(format!("{name}: {e}"));
                vec![]
            }
        }
    }

    /// Meshes of an embedded snapshot, decoded once and kept by its key.
    fn snapshot_parts(&mut self, item: &AssemblyItem) -> Vec<NamedMesh> {
        let Some(snap) = &item.embedded else { return vec![] };
        if let Some(p) = self.snapshots.get(&snap.key) {
            return p.clone();
        }
        match super::asm_embed::decode(&snap.data.0) {
            Ok(parts) => {
                self.decoded += 1;
                self.snapshots.insert(snap.key, parts.clone());
                parts
            }
            Err(e) => {
                self.notes.push(format!("{}: {e}", item.name));
                vec![]
            }
        }
    }

    /// Number of snapshots decoded by this scene (each is decoded once).
    pub fn decoded_snapshots(&self) -> usize {
        self.decoded
    }

    /// Meshes of the first board of another project file (read only, never saved back).
    fn project_parts(&mut self, base: &Path, path: &str, name: &str) -> Vec<NamedMesh> {
        let full = resolve(base, path);
        let st = stamp(&full);
        if let Some(c) = self.projects.get(&full).filter(|c| c.stamp == st) {
            self.notes.extend(c.note.clone());
            return c.parts.clone();
        }
        let (parts, note) = match super::asm_embed::project_meshes(&full) {
            Ok(parts) => (parts, None),
            Err(e) => (vec![], Some(format!("{name}: {e}"))),
        };
        self.notes.extend(note.clone());
        self.projects.insert(
            full,
            Cached {
                stamp: st,
                parts: parts.clone(),
                note,
            },
        );
        parts
    }

    /// Bounds of the built parts in assembly coordinates (from each part's own box, turned).
    pub fn bounds(&self) -> Option<(V3, V3)> {
        let mut b: Option<(V3, V3)> = None;
        for i in (0..self.parts.len()).filter(|i| self.parts[*i].mesh.triangle_count() > 0) {
            let (lo, hi) = self.part_bounds[i];
            let (r, t) = self.part_place(i);
            for c in 0..8 {
                let q = [
                    if c & 1 == 0 { lo[0] } else { hi[0] },
                    if c & 2 == 0 { lo[1] } else { hi[1] },
                    if c & 4 == 0 { lo[2] } else { hi[2] },
                ];
                let v = apply(&r, q);
                let w = [v[0] + t[0], v[1] + t[1], v[2] + t[2]];
                b = Some(match b {
                    None => (w, w),
                    Some((a, z)) => (
                        [a[0].min(w[0]), a[1].min(w[1]), a[2].min(w[2])],
                        [z[0].max(w[0]), z[1].max(w[1]), z[2].max(w[2])],
                    ),
                });
            }
        }
        b
    }

    /// Records `before` as an undo step for an edit made this frame. Edits in consecutive frames
    /// (a drag, typing) are one step. Call `end_frame` once per frame.
    pub fn note_edit(&mut self, before: &Assembly) {
        if !self.edit_run {
            self.undo.push(before.clone());
            self.redo.clear();
        }
        self.edit_run = true;
    }

    /// Ends a frame: `edited` says whether it changed the assembly.
    pub fn end_frame(&mut self, edited: bool) {
        if !edited && !self.gesture {
            self.edit_run = false;
        }
    }

    /// `end_frame` for the document `asm` as it is after the frame: a run that ended where it began
    /// (a drag cancelled with Escape) leaves no empty undo step.
    pub fn end_frame_of(&mut self, edited: bool, asm: &Assembly) {
        let was = self.edit_run;
        self.end_frame(edited);
        if was && !self.edit_run && self.undo.last() == Some(asm) {
            self.undo.pop();
        }
    }

    /// Records `before` as one undo step (a tool call, not a drag).
    pub fn push_step(&mut self, before: Assembly) {
        self.undo.push(before);
        self.redo.clear();
        self.edit_run = false;
    }

    /// Puts back the previous state; the state replaced goes to the redo stack.
    pub fn undo_step(&mut self, asm: &mut Assembly) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(asm, prev));
        self.edit_run = false;
        true
    }

    /// Takes back an undo step.
    pub fn redo_step(&mut self, asm: &mut Assembly) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(asm, next));
        self.edit_run = false;
        true
    }
}

/// Hash of everything the parts depend on.
/// The designators whose 3D bodies are left out of board `doc` (see `Project::unmounted_3d_designators`).
fn hidden_of(ws: &Workspace, doc: u64) -> Vec<String> {
    crate::project::lookup::project_of_doc(ws, doc).map_or_else(Vec::new, |p| p.unmounted_3d_designators())
}

/// The placements (offset, rotation) and the lock are left out: they do not change the meshes. The
/// models generation is in: a model file that finished loading is added by the next build.
fn key_of(asm: &Assembly, base: &Path, gen: &dyn Fn(u64) -> u64, ws: &Workspace, ctx: &dyn Fn(u64) -> ModelContext) -> u64 {
    let mut h = DefaultHasher::new();
    // An embedded snapshot counts by its key (its data is not hashed every frame).
    let content: Vec<AssemblyItem> = asm
        .items
        .iter()
        .map(|i| AssemblyItem {
            offset: [Nm(0); 3],
            rot_deg: [0.0; 3],
            locked: false,
            embedded: None,
            ..i.clone()
        })
        .collect();
    serde_json::to_string(&content).unwrap_or_default().hash(&mut h);
    // Only the items that read model files (boards, linked models and projects) follow the models being
    // loaded: an assembly made only of embedded snapshots does not rebuild when another view loads a model.
    if asm.items.iter().any(|i| i.embedded.is_none()) {
        crate::mesh3d::model_paths::models_generation().hash(&mut h);
    }
    for item in &asm.items {
        if let Some(e) = &item.embedded {
            e.key.hash(&mut h);
            continue;
        }
        match &item.source {
            AssemblySource::Board { doc } => {
                gen(*doc).hash(&mut h);
                // A change of the active variant (or of its Types) changes the bodies left out; the context
                // (folders, variables) the model files are found with.
                hidden_of(ws, *doc).hash(&mut h);
                ctx(*doc).fingerprint().hash(&mut h);
            }
            AssemblySource::Model { path } | AssemblySource::Project { path } => stamp(&resolve(base, path)).hash(&mut h),
        }
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vertices(parts: &[NamedMesh]) -> usize {
        parts.iter().map(|p| p.mesh.positions.len()).sum()
    }

    fn pcb_of(ws: &Workspace, name: &str) -> Pcb {
        match &ws.projects.iter().flat_map(|p| p.docs.iter()).find(|d| d.name == name).unwrap().kind {
            DocKind::Pcb(p) => (**p).clone(),
            _ => panic!("{name} is not a board"),
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft_asm_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Binary STL with one triangle.
    fn write_stl(path: &Path) {
        let mut bytes = vec![0u8; 80];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        for v in [0f32, 0., 0., 0., 0., 0., 2., 0., 0., 0., 2., 0.] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
        std::fs::write(path, bytes).unwrap();
    }

    fn no_gen(_: u64) -> u64 {
        0
    }

    fn no_ctx(_: u64) -> ModelContext {
        ModelContext::default()
    }

    #[test]
    fn combined_scene_has_the_vertices_of_every_visible_part() {
        let dir = temp_dir("count");
        write_stl(&dir.join("case.stl"));
        let mut ws = demo_workspace();
        let id = create_assembly(&mut ws, 1, "", None).unwrap();
        let mut asm = assembly(&ws, id).unwrap().clone();
        assert_eq!(asm.items.len(), 1, "the project's first board starts the assembly");
        add_item(&mut asm, new_item("Sensor", AssemblySource::Board { doc: 11 }));
        add_item(&mut asm, new_item("Case", AssemblySource::Model { path: "case.stl".into() }));
        add_item(&mut asm, new_item("Bracket", AssemblySource::Model { path: "bracket.step".into() }));
        let hidden = add_item(&mut asm, new_item("Hidden", AssemblySource::Board { doc: 11 }));
        asm.items[hidden].visible = false;

        let demo = pcb_of(&ws, "DemoBoard.PcbDoc");
        let sensor = pcb_of(&ws, "Sensor_V2.PcbDoc");
        let case_tris = load_file(&dir.join("case.stl")).unwrap();
        let expected = vertices(&assembly_named(&demo)) + vertices(&assembly_named(&sensor)) + case_tris.iter().map(|m| m.positions.len()).sum::<usize>();

        let mut scene = AssemblyScene {
            wait_models: true,
            ..Default::default()
        };
        let parts = scene.build(&ws, &asm, &dir, &no_ctx);
        assert_eq!(vertices(&parts), expected);
        assert_eq!(scene.notes.len(), 1, "only the missing STEP file is reported: {:?}", scene.notes);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn offset_moves_the_bounds_and_rotation_turns_points() {
        let ws = demo_workspace();
        let base = std::env::temp_dir();
        let mut scene = AssemblyScene::default();
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("Sensor", AssemblySource::Board { doc: 11 }));
        assert!(scene.refresh(&ws, &asm, &base, &no_gen, &no_ctx));
        let (lo0, hi0) = scene.bounds().unwrap();
        let local = vertices(&scene.parts);

        asm.items[0].offset = [Nm::from_mm(100.0), Nm::from_mm(-20.0), Nm::from_mm(1.6)];
        assert!(!scene.refresh(&ws, &asm, &base, &no_gen, &no_ctx), "a move is not a rebuild");
        let (lo1, hi1) = scene.bounds().unwrap();
        for k in 0..3 {
            let d = [100.0, -20.0, 1.6][k];
            assert!((lo1[k] - lo0[k] - d).abs() < 1e-3, "min axis {k}");
            assert!((hi1[k] - hi0[k] - d).abs() < 1e-3, "max axis {k}");
        }
        // The placed copies agree with the bounds, and the meshes kept are untouched.
        let world = scene.world_parts();
        let (wl, wh) = scene_bounds(&world).unwrap();
        assert!((0..3).all(|k| (wl[k] - lo1[k]).abs() < 1e-3 && (wh[k] - hi1[k]).abs() < 1e-3), "{wl:?} {lo1:?}");
        assert_eq!(vertices(&scene.parts), local);
        assert!((scene.part_matrix(0)[12] - 100.0).abs() < 1e-4 && (scene.part_matrix(0)[13] + 20.0).abs() < 1e-4);

        // A quarter turn about z maps +x to +y.
        let mut m = Mesh {
            positions: vec![[1.0, 0.0, 0.0]],
            normals: vec![[1.0, 0.0, 0.0]],
            indices: vec![],
            color: [0; 4],
        };
        transform_mesh(&mut m, [0.0; 3], [0.0, 0.0, 90.0]);
        assert!(m.positions[0][0].abs() < 1e-6 && (m.positions[0][1] - 1.0).abs() < 1e-6);
        assert!((m.normals[0][1] - 1.0).abs() < 1e-6);
        // The same turn as a model matrix: column 0 (the image of +x) is +y.
        asm.items[0].offset = [Nm(0); 3];
        asm.items[0].rot_deg = [0.0, 0.0, 90.0];
        scene.refresh(&ws, &asm, &base, &no_gen, &no_ctx);
        let t = scene.part_matrix(0);
        assert!(t[0].abs() < 1e-6 && (t[1] - 1.0).abs() < 1e-6, "{t:?}");
    }

    #[test]
    fn assembly_lookup_finds_the_board_in_its_own_project() {
        let mut ws = demo_workspace();
        assert_eq!(assembly_of_board(&ws, 2), None);
        let id = create_assembly(&mut ws, 1, "", None).unwrap();
        assert_eq!(assembly_of_board(&ws, 2), Some(id), "the new assembly starts with the project's board");
        let id2 = create_assembly(&mut ws, 0, "", Some(11)).unwrap();
        assert_eq!(assembly_of_board(&ws, 11), Some(id2));
        assert_eq!(assembly_of_board(&ws, 2), Some(id));
        // The first assembly of the project that contains the board is the one found.
        let id4 = create_assembly(&mut ws, 0, "", None).unwrap();
        assert_eq!(assembly_of_board(&ws, 11), Some(id2));
        assert_ne!(id2, id4);
        assert!(create_assembly(&mut ws, 1, "", Some(1)).is_err(), "a schematic is not a board");
    }

    #[test]
    fn demo_assembly_holds_both_boards_and_sensor_is_100_mm_away() {
        let mut ws = demo_workspace();
        let id = demo_assembly(&mut ws).unwrap();
        let asm = assembly(&ws, id).unwrap();
        assert_eq!(asm.items.len(), 2);
        assert_eq!(asm.items[1].offset[0], Nm::from_mm(100.0));
        assert_eq!(assembly_of_board(&ws, 2), Some(id));
    }

    #[test]
    fn items_can_be_added_changed_and_removed() {
        let mut asm = Assembly::default();
        let i = add_item(&mut asm, new_item("Case", AssemblySource::Model { path: "case.stl".into() }));
        set_item(
            &mut asm,
            i,
            ItemEdit {
                offset: Some([Nm::from_mm(5.0), Nm::ZERO, Nm::ZERO]),
                visible: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(asm.items[0].offset[0], Nm::from_mm(5.0));
        assert!(!asm.items[0].visible);
        assert!(set_item(
            &mut asm,
            0,
            ItemEdit {
                name: Some("  ".into()),
                ..Default::default()
            }
        )
        .is_err());
        assert!(set_item(&mut asm, 3, ItemEdit::default()).is_err());
        assert_eq!(remove_item(&mut asm, 0).unwrap().name, "Case");
        assert!(remove_item(&mut asm, 0).is_err());
    }

    #[test]
    fn a_project_item_shows_the_first_board_of_its_file() {
        let dir = temp_dir("project");
        let ws = demo_workspace();
        let text = serde_json::to_string(&ws).unwrap();
        std::fs::write(dir.join("Other.json"), &text).unwrap();
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("Other", AssemblySource::Project { path: "Other.json".into() }));
        let mut scene = AssemblyScene::default();
        let parts = scene.build(&ws, &asm, &dir, &no_ctx);
        // The first board of the file is the Sensor board (project 0 holds it first).
        assert_eq!(vertices(&parts), vertices(&assembly_named(&pcb_of(&ws, "Sensor_V2.PcbDoc"))));
        assert!(scene.notes.is_empty());
        // A missing file is a note, not a crash.
        asm.items[0].source = AssemblySource::Project { path: "missing.json".into() };
        let parts = scene.build(&ws, &asm, &dir, &no_ctx);
        assert!(parts.is_empty());
        assert_eq!(scene.notes.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn refresh_rebuilds_only_when_the_assembly_changes() {
        let ws = demo_workspace();
        let base = std::env::temp_dir();
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("Sensor", AssemblySource::Board { doc: 11 }));
        let mut scene = AssemblyScene::default();
        assert!(scene.refresh(&ws, &asm, &base, &no_gen, &no_ctx));
        assert!(!scene.refresh(&ws, &asm, &base, &no_gen, &no_ctx));
        // Moving, turning or locking an item only changes its placement: no rebuild.
        asm.items[0].rot_deg[2] = 45.0;
        asm.items[0].offset[0] = Nm::from_mm(3.0);
        asm.items[0].locked = true;
        assert!(!scene.refresh(&ws, &asm, &base, &no_gen, &no_ctx));
        assert_eq!(scene.item_place[0], ([3.0, 0.0, 0.0], [0.0, 0.0, 45.0]));
        assert!(scene.refresh(&ws, &asm, &base, &|_| 7, &no_ctx), "a board edit (edit counter change) rebuilds");
        assert!(!scene.refresh(&ws, &asm, &base, &|_| 7, &no_ctx));
        asm.items[0].name = "Sensor board".into();
        assert!(scene.refresh(&ws, &asm, &base, &|_| 7, &no_ctx), "a rename changes the parts' names");
    }

    #[test]
    fn undo_steps_group_a_drag_and_redo_brings_it_back() {
        let mut scene = AssemblyScene::default();
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("A", AssemblySource::Model { path: "a.stl".into() }));
        let before = asm.clone();
        for _ in 0..3 {
            asm.items[0].rot_deg[0] += 1.0;
            scene.note_edit(&before);
            scene.end_frame(true);
        }
        scene.end_frame(false);
        assert_eq!(scene.undo.len(), 1, "a drag is one step");
        assert!(scene.undo_step(&mut asm));
        assert_eq!(asm, before);
        assert!(scene.redo_step(&mut asm));
        assert_eq!(asm.items[0].rot_deg[0], 3.0);
    }

    /// A small STEP file written by our own STEP writer: one 10 x 6 x 2 mm box.
    fn write_step(path: &Path) {
        let m = crate::project::tools3d::tests_cube([0.0; 3], [10.0, 6.0, 2.0]);
        std::fs::write(path, crate::output::step::write_meshes(&[m], "box")).unwrap();
    }

    #[test]
    fn step_stl_and_obj_models_are_imported() {
        let dir = temp_dir("models");
        write_step(&dir.join("box.step"));
        write_stl(&dir.join("tri.stl"));
        std::fs::write(dir.join("quad.obj"), "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n").unwrap();
        let ws = demo_workspace();
        let mut asm = Assembly::default();
        for f in ["box.step", "tri.stl", "quad.obj"] {
            add_item(&mut asm, new_item(f, source_for_path(f)));
        }
        // A pasted absolute path with quotes works as well.
        add_item(&mut asm, new_item("quoted", source_for_path(&format!("\"{}\"", dir.join("tri.stl").display()))));
        let mut scene = AssemblyScene {
            wait_models: true,
            ..Default::default()
        };
        assert!(scene.refresh(&ws, &asm, &dir, &no_gen, &no_ctx));
        assert!(scene.notes.is_empty(), "{:?}", scene.notes);
        for i in 0..4 {
            assert!(scene.part_item.contains(&i), "item {i} has meshes: {:?}", scene.part_item);
        }
        let (lo, hi) = scene_bounds(
            &scene
                .parts
                .iter()
                .zip(&scene.part_item)
                .filter(|(_, i)| **i == 0)
                .map(|(p, _)| p.clone())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!((hi[0] - lo[0] - 10.0).abs() < 1e-3 && (hi[2] - lo[2] - 2.0).abs() < 1e-3, "{lo:?} {hi:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Without waiting, a STEP item is read on a worker thread: listed as loading, then it arrives.
    #[test]
    fn a_model_read_in_the_background_arrives_with_a_later_refresh() {
        let dir = temp_dir("bg");
        write_step(&dir.join("bg.step"));
        let ws = demo_workspace();
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("bg", source_for_path("bg.step")));
        let mut scene = AssemblyScene::default();
        scene.refresh(&ws, &asm, &dir, &no_gen, &no_ctx);
        let t = std::time::Instant::now();
        while scene.parts.is_empty() && t.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(5));
            scene.refresh(&ws, &asm, &dir, &no_gen, &no_ctx);
        }
        assert!(!scene.parts.is_empty(), "loading: {:?} notes: {:?}", scene.loading, scene.notes);
        assert!(scene.loading.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_saved_project_file_is_imported_as_its_board() {
        let dir = temp_dir("prjpcb");
        let ws = demo_workspace();
        // Save the demo workspace in the project-files layout (a group file and one folder per project).
        let group = dir.join("Demo.DsnWrk");
        crate::project::files::save_layout(&group, &ws, &|_| true, true).unwrap();
        let prj = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .flat_map(|e| std::fs::read_dir(e.path()).into_iter().flatten().flatten())
            .map(|e| e.path())
            .find(|p| crate::project::files::is_project_path(p))
            .expect("a .PrjPcb was written");
        for path in [prj.display().to_string(), group.display().to_string()] {
            let src = source_for_path(&path);
            assert!(matches!(src, AssemblySource::Project { .. }), "{path}");
            let mut asm = Assembly::default();
            add_item(&mut asm, new_item("Other", src));
            let mut scene = AssemblyScene::default();
            let parts = scene.build(&ws, &asm, &dir, &no_ctx);
            assert!(scene.notes.is_empty(), "{path}: {:?}", scene.notes);
            assert!(vertices(&parts) > 0, "{path}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn paths_are_cleaned_and_sorted_by_kind() {
        assert_eq!(clean_path("  'a b.stl' "), "a b.stl");
        assert!(matches!(source_for_path("x/Board.PrjPcb"), AssemblySource::Project { .. }));
        assert!(matches!(source_for_path("case.STEP"), AssemblySource::Model { .. }));
        if let Some(home) = std::env::var_os("HOME") {
            assert_eq!(clean_path("~/m.stl"), Path::new(&home).join("m.stl").display().to_string());
        }
    }
}
