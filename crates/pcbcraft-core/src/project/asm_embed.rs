//! Assembly item files: paths stored relative to the project folder, missing files, and 3D
//! snapshots embedded in the assembly document.
//!
//! - A file inside the project folder (the folder of the saved workspace, `assembly_ops::base_dir`) or
//!   inside a sibling of it (the library folder next to the project) is stored relative to the project
//!   folder ("Models/case.step", "../PCBCraft/3D Models/x.step"), so the project can be moved with its
//!   neighbours. Any other file is stored absolute.
//! - A snapshot is the item's meshes, quantised (positions as 16-bit steps of the mesh's box, normals
//!   as 8-bit), deflated and kept in the document (`AssemblySnapshot`). The item's source path stays as
//!   the origin it can be taken again from.

use crate::mesh3d::build::NamedMesh;
use crate::mesh3d::Mesh;
use crate::model::*;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::assembly_ops::{clean_path, resolve};

// ---------------------------------------------------------------- paths

/// `p` with `.` and `..` folded away (text only, the file need not exist).
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// The path to store for `file` in an assembly of project folder `base`: relative to `base` when the
/// file is inside it or inside a sibling folder (same parent), else absolute.
pub fn store_path(base: &Path, file: &Path) -> String {
    let base = normalize(base);
    let file = normalize(file);
    if !file.is_absolute() {
        return file.display().to_string();
    }
    if let Ok(rel) = file.strip_prefix(&base) {
        return rel.display().to_string();
    }
    if let Some(parent) = base.parent().filter(|p| p.parent().is_some()) {
        if let Ok(rel) = file.strip_prefix(parent) {
            return Path::new("..").join(rel).display().to_string();
        }
    }
    file.display().to_string()
}

/// As `store_path` for a typed or pasted path: a relative text stays as typed.
pub fn store_typed(base: &Path, typed: &str) -> String {
    let t = clean_path(typed);
    if Path::new(&t).is_absolute() {
        store_path(base, Path::new(&t))
    } else {
        t
    }
}

/// The full file an item's path names (relative paths from `base`, `..` folded).
pub fn full_path(base: &Path, stored: &str) -> PathBuf {
    normalize(&resolve(base, stored))
}

/// The file path of an item's source (None for a board of the workspace).
pub fn source_path(src: &AssemblySource) -> Option<&str> {
    match src {
        AssemblySource::Board { .. } => None,
        AssemblySource::Model { path } | AssemblySource::Project { path } => Some(path),
    }
}

/// Whether the item's file is missing: a model or project item, not embedded, whose file is not there.
pub fn is_missing(base: &Path, item: &AssemblyItem) -> bool {
    item.embedded.is_none() && source_path(&item.source).is_some_and(|p| !full_path(base, p).exists())
}

/// Points item `i` at `file` (stored relative when it can be), keeping its placement, rotation, lock,
/// colour and mates. A model item stays a model and a project item a project.
pub fn relocate(asm: &mut Assembly, i: usize, base: &Path, file: &Path) -> Result<(), String> {
    let item = asm.items.get_mut(i).ok_or_else(|| format!("No item {i}"))?;
    let stored = store_path(base, file);
    match &mut item.source {
        AssemblySource::Model { path } | AssemblySource::Project { path } => *path = stored,
        AssemblySource::Board { .. } => return Err("A board of the workspace has no file to locate".into()),
    }
    Ok(())
}

// ---------------------------------------------------------------- snapshots

/// Why an item cannot be embedded (None when it can).
pub fn embed_refusal(item: &AssemblyItem) -> Option<&'static str> {
    match item.source {
        AssemblySource::Board { .. } => Some("A board of this project is always linked: it follows its edits"),
        _ => None,
    }
}

/// The meshes of the first board of a project file (`.PrjPcb`, `.DsnWrk` or `.json`).
pub fn project_meshes(full: &Path) -> Result<Vec<NamedMesh>, String> {
    if !full.exists() {
        return Err(format!("cannot read {}: no such file", full.display()));
    }
    let other = crate::project::files::load_any(full)
        .map_err(|e| format!("not a PCBCraft project file: {e}"))?
        .ws;
    let first = other.projects.iter().flat_map(|p| p.docs.iter()).find_map(|d| match &d.kind {
        DocKind::Pcb(p) => Some(p),
        _ => None,
    });
    match first {
        Some(p) => Ok(crate::mesh3d::build::assembly_named(p)),
        None => Err("the project has no board".into()),
    }
}

/// The meshes of a model file (waits for the read; through the app's model store).
pub fn model_meshes(full: &Path, name: &str) -> Result<Vec<NamedMesh>, String> {
    if !full.exists() {
        return Err(format!("cannot read {}: no such file", full.display()));
    }
    let meshes = crate::mesh3d::model_paths::loader().blocking(full)?;
    Ok(meshes
        .iter()
        .filter(|m| !m.indices.is_empty())
        .map(|m| NamedMesh {
            name: name.to_string(),
            kind: "model",
            mesh: m.clone(),
        })
        .collect())
}

/// Takes a snapshot of `item` from its file (relative paths from `base`).
pub fn take_snapshot(base: &Path, item: &AssemblyItem) -> Result<AssemblySnapshot, String> {
    if let Some(why) = embed_refusal(item) {
        return Err(why.into());
    }
    let parts = match &item.source {
        AssemblySource::Model { path } => model_meshes(&full_path(base, path), &item.name)?,
        AssemblySource::Project { path } => project_meshes(&full_path(base, path))?,
        AssemblySource::Board { .. } => unreachable!(),
    };
    if parts.iter().all(|p| p.mesh.indices.is_empty()) {
        return Err(format!("{}: the file has no triangles", item.name));
    }
    Ok(snapshot_of(&parts))
}

/// A snapshot of `parts`.
pub fn snapshot_of(parts: &[NamedMesh]) -> AssemblySnapshot {
    let data = encode(parts);
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    let triangles = parts.iter().map(|p| p.mesh.indices.len() as u64 / 3).sum();
    AssemblySnapshot {
        key: h.finish(),
        triangles,
        data: SnapshotData(Arc::new(data)),
    }
}

/// Turns Embed on or off for item `i`. On: a snapshot is taken from the file. Off: back to the link
/// when the origin file exists; when it does not, `drop_missing` must be true (the user confirmed
/// dropping the snapshot), else an error says the confirmation is needed.
pub fn set_embedded(asm: &mut Assembly, i: usize, base: &Path, on: bool, drop_missing: bool) -> Result<(), String> {
    let item = asm.items.get_mut(i).ok_or_else(|| format!("No item {i}"))?;
    if on {
        let snap = take_snapshot(base, item)?;
        item.embedded = Some(snap);
        return Ok(());
    }
    if item.embedded.is_none() {
        return Ok(());
    }
    let origin_ok = source_path(&item.source).is_some_and(|p| full_path(base, p).exists());
    if !origin_ok && !drop_missing {
        return Err("The original file is not found: confirm to drop the snapshot".into());
    }
    item.embedded = None;
    Ok(())
}

/// Takes the snapshot of embedded item `i` again from its origin file.
pub fn update_snapshot(asm: &mut Assembly, i: usize, base: &Path) -> Result<(), String> {
    let item = asm.items.get_mut(i).ok_or_else(|| format!("No item {i}"))?;
    if item.embedded.is_none() {
        return Err(format!("{} is not embedded", item.name));
    }
    item.embedded = Some(take_snapshot(base, item)?);
    Ok(())
}

/// "12.3 KB" / "1.4 MB" for a byte count.
pub fn size_text(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

const MAGIC: &[u8; 4] = b"PCS1";
const KINDS: [&str; 6] = ["model", "board", "copper", "mask", "silk", "body"];

/// Quantised, deflated bytes of `parts`.
pub fn encode(parts: &[NamedMesh]) -> Vec<u8> {
    let mut b: Vec<u8> = Vec::new();
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    for p in parts {
        let m = &p.mesh;
        b.push(KINDS.iter().position(|k| *k == p.kind).unwrap_or(0) as u8);
        let name = p.name.as_bytes();
        b.extend_from_slice(&(name.len().min(u16::MAX as usize) as u16).to_le_bytes());
        b.extend_from_slice(&name[..name.len().min(u16::MAX as usize)]);
        b.extend_from_slice(&m.color);
        let (lo, hi) = if m.positions.is_empty() { ([0.0; 3], [0.0; 3]) } else { m.bounds() };
        let has_normals = m.normals.len() == m.positions.len();
        b.extend_from_slice(&(m.positions.len() as u32).to_le_bytes());
        b.extend_from_slice(&(m.indices.len() as u32).to_le_bytes());
        b.push(u8::from(has_normals));
        for v in lo.iter().chain(hi.iter()) {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for q in &m.positions {
            for k in 0..3 {
                let ext = hi[k] - lo[k];
                let t = if ext > 0.0 {
                    ((q[k] - lo[k]) / ext * 65535.0).round().clamp(0.0, 65535.0) as u16
                } else {
                    0
                };
                b.extend_from_slice(&t.to_le_bytes());
            }
        }
        if has_normals {
            for n in &m.normals {
                for v in n {
                    b.push((v.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8);
                }
            }
        }
        // Indices as differences from the previous one (zig-zag), which deflate packs well.
        let mut prev = 0i64;
        for &i in &m.indices {
            let d = i as i64 - prev;
            prev = i as i64;
            b.extend_from_slice(&(((d << 1) ^ (d >> 63)) as u32).to_le_bytes());
        }
    }
    miniz_oxide::deflate::compress_to_vec(&b, 8)
}

/// The meshes of a snapshot's bytes.
pub fn decode(data: &[u8]) -> Result<Vec<NamedMesh>, String> {
    let raw = miniz_oxide::inflate::decompress_to_vec(data).map_err(|e| format!("the embedded snapshot is damaged ({e:?})"))?;
    let mut r = Reader { b: &raw, at: 0 };
    if r.take(4)? != MAGIC {
        return Err("not an assembly snapshot".into());
    }
    let n = r.u32()? as usize;
    let mut out = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
        let kind = KINDS.get(r.take(1)?[0] as usize).copied().unwrap_or("model");
        let len = r.u16()? as usize;
        let name = String::from_utf8_lossy(r.take(len)?).into_owned();
        let c = r.take(4)?;
        let color = [c[0], c[1], c[2], c[3]];
        let nv = r.u32()? as usize;
        let ni = r.u32()? as usize;
        let has_normals = r.take(1)?[0] != 0;
        let mut lohi = [0f32; 6];
        for v in &mut lohi {
            *v = r.f32()?;
        }
        let mut positions = Vec::with_capacity(nv.min(1 << 24));
        for _ in 0..nv {
            let mut q = [0f32; 3];
            for (k, v) in q.iter_mut().enumerate() {
                *v = lohi[k] + r.u16()? as f32 / 65535.0 * (lohi[3 + k] - lohi[k]);
            }
            positions.push(q);
        }
        let mut normals = Vec::with_capacity(if has_normals { nv.min(1 << 24) } else { 0 });
        if has_normals {
            for _ in 0..nv {
                let t = r.take(3)?;
                normals.push([t[0], t[1], t[2]].map(|x| x as i8 as f32 / 127.0));
            }
        }
        let mut indices = Vec::with_capacity(ni.min(1 << 26));
        let mut prev = 0i64;
        for _ in 0..ni {
            let z = r.u32()? as i64;
            prev += (z >> 1) ^ -(z & 1);
            if prev < 0 || prev as usize >= nv {
                return Err("the embedded snapshot is damaged (index out of range)".into());
            }
            indices.push(prev as u32);
        }
        out.push(NamedMesh {
            name,
            kind,
            mesh: Mesh {
                positions,
                normals,
                indices,
                color,
            },
        });
    }
    Ok(out)
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or("the embedded snapshot is damaged (too short)")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let t = self.take(2)?;
        Ok(u16::from_le_bytes([t[0], t[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let t = self.take(4)?;
        Ok(u32::from_le_bytes([t[0], t[1], t[2], t[3]]))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }
}

#[cfg(test)]
mod tests {
    use super::super::assembly_ops::{add_item, new_item, AssemblyScene};
    use super::*;
    use crate::mesh3d::model_paths::ModelContext;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft_embed_{tag}_{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_step(path: &Path, hi: [f32; 3]) {
        let m = crate::project::tools3d::tests_cube([0.0; 3], hi);
        std::fs::write(path, crate::output::step::write_meshes(&[m], "box")).unwrap();
    }

    fn scene_waiting() -> AssemblyScene {
        let mut s = AssemblyScene::default();
        s.wait_models = true;
        s
    }

    fn tris(parts: &[NamedMesh]) -> usize {
        parts.iter().map(|p| p.mesh.indices.len() / 3).sum()
    }

    #[test]
    fn files_in_the_project_or_a_sibling_folder_are_stored_relative_and_survive_a_move() {
        let root = temp_dir("move");
        let proj = root.join("Work").join("Proj");
        let lib = root.join("Work").join("Lib").join("3D Models");
        std::fs::create_dir_all(proj.join("Models")).unwrap();
        std::fs::create_dir_all(&lib).unwrap();
        write_step(&proj.join("Models").join("case.step"), [5.0, 5.0, 5.0]);
        write_step(&lib.join("part.step"), [2.0, 2.0, 2.0]);
        let inside = store_path(&proj, &proj.join("Models").join("case.step"));
        let sibling = store_path(&proj, &lib.join("part.step"));
        assert_eq!(inside, Path::new("Models").join("case.step").display().to_string());
        assert_eq!(sibling, Path::new("..").join("Lib").join("3D Models").join("part.step").display().to_string());
        let far_path = if cfg!(windows) { r"C:\opt\elsewhere\x.step" } else { "/opt/elsewhere/x.step" };
        let far = store_path(&proj, Path::new(far_path));
        assert_eq!(far, far_path, "a file far away stays absolute");
        // A pasted absolute path is stored the same way; a typed relative one stays as typed.
        assert_eq!(store_typed(&proj, &format!("\"{}\"", proj.join("Models").join("case.step").display())), inside);
        assert_eq!(store_typed(&proj, "a/b.stl"), "a/b.stl");

        let mut item = new_item("Case", AssemblySource::Model { path: inside.clone() });
        let part = new_item("Part", AssemblySource::Model { path: sibling.clone() });
        assert!(!is_missing(&proj, &item) && !is_missing(&proj, &part));
        // Move the whole folder (project and library together): both still resolve.
        let moved = root.join("Moved");
        std::fs::rename(root.join("Work"), &moved).unwrap();
        let proj2 = moved.join("Proj");
        assert!(!is_missing(&proj2, &item) && !is_missing(&proj2, &part));
        assert_eq!(full_path(&proj2, &sibling), moved.join("Lib").join("3D Models").join("part.step"));
        assert!(is_missing(&proj, &item), "the old place is gone");
        item.source = AssemblySource::Model { path: "nothing.step".into() };
        assert!(is_missing(&proj2, &item));
        assert!(
            !is_missing(&proj2, &new_item("B", AssemblySource::Board { doc: 1 })),
            "a board item has no file"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn locate_repoints_the_file_and_keeps_placement_lock_and_mates() {
        let dir = temp_dir("locate");
        write_step(&dir.join("found.step"), [3.0, 3.0, 3.0]);
        let mut asm = Assembly::default();
        let mut it = new_item(
            "Case",
            AssemblySource::Model {
                path: "/gone/case.step".into(),
            },
        );
        it.offset = [crate::units::Nm::from_mm(4.0), crate::units::Nm::ZERO, crate::units::Nm::from_mm(-1.0)];
        it.rot_deg = [0.0, 10.0, 45.0];
        it.locked = true;
        add_item(&mut asm, new_item("Other", AssemblySource::Model { path: "o.stl".into() }));
        add_item(&mut asm, it.clone());
        let mate = Mate {
            kind: MateKind::Distance,
            a: MateRef {
                item: 0,
                feature: Feature3::Point { p: [0.0; 3] },
            },
            b: MateRef {
                item: 1,
                feature: Feature3::Point { p: [1.0; 3] },
            },
            value: 2.0,
        };
        asm.mates.push(mate);
        assert!(is_missing(&dir, &asm.items[1]));
        relocate(&mut asm, 1, &dir, &dir.join("found.step")).unwrap();
        let got = &asm.items[1];
        assert_eq!(got.source, AssemblySource::Model { path: "found.step".into() });
        assert_eq!((got.offset, got.rot_deg, got.locked, &got.name), (it.offset, it.rot_deg, true, &it.name));
        assert_eq!(asm.mates, vec![mate]);
        assert!(!is_missing(&dir, &asm.items[1]));
        let mut b = Assembly::default();
        add_item(&mut b, new_item("B", AssemblySource::Board { doc: 2 }));
        assert!(relocate(&mut b, 0, &dir, &dir.join("found.step")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_embedded_model_survives_save_and_load_without_its_file() {
        let dir = temp_dir("roundtrip");
        write_step(&dir.join("box.step"), [30.0, 20.0, 8.0]);
        let ws = demo_workspace();
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("Box", AssemblySource::Model { path: "box.step".into() }));
        let linked = scene_waiting().build(&ws, &asm, &dir, &|_| ModelContext::default());
        set_embedded(&mut asm, 0, &dir, true, false).unwrap();
        let snap = asm.items[0].embedded.clone().unwrap();
        assert_eq!(snap.triangles as usize, tris(&linked));
        // Save, delete the file, load: the same triangles, no note about a missing file.
        let text = serde_json::to_string(&asm).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let back: Assembly = serde_json::from_str(&text).unwrap();
        assert_eq!(back, asm);
        assert!(!is_missing(&dir, &back.items[0]), "an embedded item is never missing");
        let mut scene = scene_waiting();
        let parts = scene.build(&ws, &back, &dir, &|_| ModelContext::default());
        assert!(scene.notes.is_empty(), "{:?}", scene.notes);
        assert_eq!(tris(&parts), tris(&linked));
        // The box is the same within the quantisation step.
        let (lo, hi) = super::super::assembly_ops::scene_bounds(&parts).unwrap();
        assert!((hi[0] - lo[0] - 30.0).abs() < 1e-3 && (hi[2] - lo[2] - 8.0).abs() < 1e-3, "{lo:?} {hi:?}");
        // A document without snapshots does not mention them (no format change).
        let plain = serde_json::to_string(&Assembly {
            items: vec![new_item("X", AssemblySource::Board { doc: 1 })],
            ..Default::default()
        })
        .unwrap();
        assert!(!plain.contains("embedded"));
    }

    #[test]
    fn an_embedded_project_board_is_decoded_once_and_not_per_frame() {
        let dir = temp_dir("project");
        let ws = demo_workspace();
        std::fs::write(dir.join("Other.json"), serde_json::to_string(&ws).unwrap()).unwrap();
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("Other", AssemblySource::Project { path: "Other.json".into() }));
        let direct = project_meshes(&dir.join("Other.json")).unwrap();
        set_embedded(&mut asm, 0, &dir, true, false).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let mut scene = AssemblyScene::default();
        assert!(scene.refresh(&ws, &asm, &dir, &|_| 0, &|_| ModelContext::default()));
        assert_eq!(tris(&scene.parts), tris(&direct));
        assert_eq!(scene.decoded_snapshots(), 1);
        for _ in 0..3 {
            assert!(!scene.refresh(&ws, &asm, &dir, &|_| 0, &|_| ModelContext::default()), "no rebuild per frame");
        }
        asm.items[0].name = "Renamed".into();
        assert!(scene.refresh(&ws, &asm, &dir, &|_| 0, &|_| ModelContext::default()));
        assert_eq!(scene.decoded_snapshots(), 1, "a rebuild takes the decoded meshes from the cache");
    }

    #[test]
    fn unchecking_embed_goes_back_to_the_link_or_needs_a_confirmation() {
        let dir = temp_dir("uncheck");
        write_step(&dir.join("a.step"), [1.0, 2.0, 3.0]);
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("A", AssemblySource::Model { path: "a.step".into() }));
        set_embedded(&mut asm, 0, &dir, true, false).unwrap();
        // The origin exists: back to the link at once.
        set_embedded(&mut asm, 0, &dir, false, false).unwrap();
        assert!(asm.items[0].embedded.is_none());
        assert_eq!(asm.items[0].source, AssemblySource::Model { path: "a.step".into() }, "the link is the origin");
        // Without the origin: refused unless confirmed.
        set_embedded(&mut asm, 0, &dir, true, false).unwrap();
        std::fs::remove_file(dir.join("a.step")).unwrap();
        assert!(set_embedded(&mut asm, 0, &dir, false, false).is_err());
        assert!(asm.items[0].embedded.is_some());
        assert!(update_snapshot(&mut asm, 0, &dir).is_err(), "no origin to take it again from");
        assert!(asm.items[0].embedded.is_some(), "a failed update keeps the snapshot");
        set_embedded(&mut asm, 0, &dir, false, true).unwrap();
        assert!(asm.items[0].embedded.is_none());
        assert!(is_missing(&dir, &asm.items[0]));
        // A board of the workspace is never embedded.
        add_item(&mut asm, new_item("B", AssemblySource::Board { doc: 2 }));
        assert!(set_embedded(&mut asm, 1, &dir, true, false).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn update_snapshot_takes_the_changed_origin() {
        let dir = temp_dir("update");
        write_step(&dir.join("a.step"), [1.0, 1.0, 1.0]);
        let mut asm = Assembly::default();
        add_item(&mut asm, new_item("A", AssemblySource::Model { path: "a.step".into() }));
        set_embedded(&mut asm, 0, &dir, true, false).unwrap();
        let k0 = asm.items[0].embedded.as_ref().unwrap().key;
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_step(&dir.join("a.step"), [9.0, 1.0, 1.0]);
        update_snapshot(&mut asm, 0, &dir).unwrap();
        let parts = decode(&asm.items[0].embedded.as_ref().unwrap().data.0).unwrap();
        let (lo, hi) = super::super::assembly_ops::scene_bounds(&parts).unwrap();
        assert!((hi[0] - lo[0] - 9.0).abs() < 1e-3);
        assert_ne!(asm.items[0].embedded.as_ref().unwrap().key, k0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_snapshot_is_small() {
        // The demo board with its bodies: the snapshot is well below the raw f32 meshes.
        let ws = demo_workspace();
        let pcb = ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find_map(|d| if let DocKind::Pcb(p) = &d.kind { Some(p) } else { None })
            .unwrap();
        let parts = crate::mesh3d::build::assembly_named(pcb);
        let raw: usize = parts.iter().map(|p| p.mesh.positions.len() * 24 + p.mesh.indices.len() * 4).sum();
        let snap = snapshot_of(&parts);
        assert!(snap.data.0.len() * 3 < raw, "snapshot {} bytes, raw {raw}", snap.data.0.len());
        let back = decode(&snap.data.0).unwrap();
        assert_eq!(tris(&back), tris(&parts));
        assert_eq!(
            back.iter().map(|p| p.kind).collect::<Vec<_>>(),
            parts.iter().map(|p| p.kind).collect::<Vec<_>>()
        );
        // The base64 text of the JSON stays near the compressed size.
        let json = serde_json::to_string(&snap).unwrap();
        assert!(json.len() < snap.data.0.len() * 14 / 10 + 200);
        assert!(
            decode(&snap.data.0[..snap.data.0.len() / 2]).is_err(),
            "a cut snapshot is an error, not a crash"
        );
        assert_eq!(size_text(2048), "2.0 KB");
    }
}
