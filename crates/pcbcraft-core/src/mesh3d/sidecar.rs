//! Sidecar meshes: the tessellated meshes of a model kept next to the model file, `<model>.pcbmesh`, in the
//! library's `3D Models` folder (`<library>/3D Models/`) or the project's (`<project>/Libs/3D Models/`).
//! A library opens fast in any project because its models come with their meshes; a copy of a model that
//! moves with its sidecar keeps them too.
//!
//! The sidecar is a `model_cache` file (PCBMESH1 layout, checksum included) whose key is a header:
//! `pcbmesh-sidecar tess<TESS_VERSION>|size<bytes>|mtime<unix nanoseconds>|fnv<hash of the model bytes>`.
//! The header carries no path, so a folder that moves keeps working.
//!
//! A sidecar is used when its tessellator version and size match the model, and either the modification
//! time matches or the FNV hash of the model bytes does (a copy usually gets a new modification time). A
//! sidecar that does not match is rebuilt from the model and replaced (`Loader::build`, see `model_paths`).

use super::{model_cache, Mesh};
use crate::interop::step::TESS_VERSION;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The folder, inside a library or a project's `Libs` folder, that holds the model files.
pub const MODELS_FOLDER: &str = "3D Models";
/// Added to a model's file name to get its sidecar (`R_0603.stp` -> `R_0603.stp.pcbmesh`).
pub const EXT: &str = "pcbmesh";

/// The sidecar file of a model file.
pub fn path_of(model: &Path) -> PathBuf {
    let mut name = model.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(EXT);
    model.with_file_name(name)
}

/// Modification time as nanoseconds since the Unix epoch (0 before it).
pub fn mtime_ns(t: SystemTime) -> u128 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

/// The header of a sidecar: what the model was when its meshes were built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub size: u64,
    pub mtime_ns: u128,
    pub fnv: u64,
    pub tess: u32,
}

impl Header {
    /// The header of a model with these bytes and modification time, for tessellator `tess`.
    pub fn of(bytes: &[u8], mtime: SystemTime, tess: u32) -> Header {
        Header {
            size: bytes.len() as u64,
            mtime_ns: mtime_ns(mtime),
            fnv: model_cache::fnv1a(bytes),
            tess,
        }
    }

    /// The key text stored in the sidecar.
    pub fn key(&self) -> String {
        format!(
            "pcbmesh-sidecar tess{}|size{}|mtime{}|fnv{:016x}",
            self.tess, self.size, self.mtime_ns, self.fnv
        )
    }

    /// Reads a key written by `key`; None for anything else.
    pub fn parse(key: &str) -> Option<Header> {
        let rest = key.strip_prefix("pcbmesh-sidecar ")?;
        let mut parts = rest.split('|');
        let tess = parts.next()?.strip_prefix("tess")?.parse().ok()?;
        let size = parts.next()?.strip_prefix("size")?.parse().ok()?;
        let mtime_ns = parts.next()?.strip_prefix("mtime")?.parse().ok()?;
        let fnv = u64::from_str_radix(parts.next()?.strip_prefix("fnv")?, 16).ok()?;
        parts.next().is_none().then_some(Header { size, mtime_ns, fnv, tess })
    }
}

/// The meshes of the sidecar of `model`, when it matches the model: `bytes` are the model's bytes and
/// `mtime` its modification time. None when there is no sidecar, it is unreadable, or it does not match.
pub fn read_matching(model: &Path, bytes: &[u8], mtime: SystemTime) -> Option<Vec<Mesh>> {
    let raw = std::fs::read(path_of(model)).ok()?;
    let (key, meshes) = model_cache::decode_keyed(&raw)?;
    let h = Header::parse(&key)?;
    if h.tess != TESS_VERSION || h.size != bytes.len() as u64 {
        return None;
    }
    let same_time = h.mtime_ns == mtime_ns(mtime);
    (same_time || h.fnv == model_cache::fnv1a(bytes)).then_some(meshes)
}

/// Writes the sidecar of `model` (replacing an old one). The file goes through a temporary name and a
/// rename, so a reader never sees half a file. An error leaves the old sidecar as it was.
pub fn write(model: &Path, bytes: &[u8], mtime: SystemTime, meshes: &[Mesh]) -> std::io::Result<()> {
    let header = Header::of(bytes, mtime, TESS_VERSION);
    let target = path_of(model);
    let tmp = target.with_file_name(format!(
        "{}.{}.tmp",
        target.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    std::fs::write(&tmp, model_cache::encode(&header.key(), meshes))?;
    std::fs::rename(&tmp, &target).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft_sidecar_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tri() -> Mesh {
        Mesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            color: [9, 8, 7, 255],
        }
    }

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn sidecar_name_appends_the_extension() {
        assert_eq!(
            path_of(Path::new("/lib/3D Models/R_0603.stp")),
            PathBuf::from("/lib/3D Models/R_0603.stp.pcbmesh")
        );
    }

    #[test]
    fn header_round_trips_through_its_key() {
        let h = Header::of(b"ISO-10303-21;", at(1234), 7);
        assert_eq!(Header::parse(&h.key()), Some(h));
        assert!(Header::parse("pcbmesh1 tess1").is_none());
        assert!(Header::parse(&format!("{}|extra", h.key())).is_none());
    }

    #[test]
    fn a_sidecar_matches_by_time_or_by_hash_and_never_by_size_alone() {
        let dir = temp_dir("match");
        let model = dir.join("m.stl");
        let bytes = b"0123456789";
        std::fs::write(&model, bytes).unwrap();
        write(&model, bytes, at(100), &[tri()]).unwrap();
        // Same size and time: used.
        assert_eq!(read_matching(&model, bytes, at(100)).map(|m| m.len()), Some(1));
        // Copied (new time), same bytes: used through the hash.
        assert!(read_matching(&model, bytes, at(555)).is_some());
        // Same size, different bytes and time: not used.
        assert!(read_matching(&model, b"0123456780", at(555)).is_none());
        // Different size: not used.
        assert!(read_matching(&model, b"0123", at(100)).is_none());
        // No sidecar: not used.
        assert!(read_matching(&dir.join("other.stl"), bytes, at(100)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sidecar_of_another_tessellator_version_is_not_used() {
        let dir = temp_dir("tess");
        let model = dir.join("t.stl");
        let bytes = b"abc";
        let h = Header::of(bytes, at(7), TESS_VERSION + 1);
        let raw = model_cache::encode(&h.key(), &[tri()]);
        std::fs::write(path_of(&model), raw).unwrap();
        assert!(read_matching(&model, bytes, at(7)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_leaves_no_temporary_file_behind() {
        let dir = temp_dir("tmp");
        let model = dir.join("w.stl");
        write(&model, b"x", at(1), &[tri()]).unwrap();
        write(&model, b"x", at(1), &[tri(), tri()]).unwrap();
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["w.stl.pcbmesh".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
