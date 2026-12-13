//! Persistent cache of tessellated model meshes (3D models, see `model_paths::loader`).
//!
//! One file per model in `<cache dir>/PCBCraft/models/`, named by the FNV-1a hash of its key. The key
//! is the absolute path, the file size, the modification time (nanoseconds) and the format and
//! tessellator versions (`interop::step::TESS_VERSION`); the full key text is stored in the file and
//! must match, so a changed model, a changed tessellator or a hash collision rebuilds the entry.
//!
//! Binary layout (all numbers little-endian):
//! `MAGIC (8 bytes) | u32 FORMAT | u32 key length | key bytes | u32 mesh count |`
//! per mesh: `[u8; 4] colour | u32 vertex count | positions (f32 x 3 each) | normals (f32 x 3 each) |
//! u32 index count | indices (u32 each)`, then `u64 checksum` (FNV-1a of every byte before it).
//! Anything that does not parse, or whose checksum or key differs, is ignored and rebuilt.
//!
//! The directory: `PCBCRAFT_CACHE_DIR` when set; off when `PCBCRAFT_NO_PREFS` is set and in tests; else
//! the OS cache folder (`~/Library/Caches`, `%LOCALAPPDATA%`, or `$XDG_CACHE_HOME`/`~/.cache`).

use super::Mesh;
use crate::interop::step::TESS_VERSION;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 8] = b"PCBMESH1";
/// Layout version of the file (see the module notes).
pub const FORMAT: u32 = 1;

/// The cache folder for models, or None when the disk cache is off.
pub fn default_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("PCBCRAFT_CACHE_DIR") {
        if !d.is_empty() {
            return Some(PathBuf::from(d));
        }
    }
    if cfg!(test) || std::env::var_os("PCBCRAFT_NO_PREFS").is_some() {
        return None;
    }
    os_cache_root().map(|r| r.join(crate::util::APP_NAME).join("models"))
}

fn os_cache_root() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("LOCALAPPDATA") {
        return Some(PathBuf::from(d));
    }
    if let Some(x) = std::env::var_os("XDG_CACHE_HOME") {
        return Some(PathBuf::from(x));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    Some(if cfg!(target_os = "macos") {
        home.join("Library").join("Caches")
    } else {
        home.join(".cache")
    })
}

/// FNV-1a, 64 bit: stable across builds and platforms (unlike `DefaultHasher`).
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The key text of a model file: path, size, modification time and the versions.
pub fn key_text(path: &Path, size: u64, mtime: SystemTime, tess_version: u32) -> String {
    let nanos = mtime.duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("pcbmesh{FORMAT} tess{tess_version}|{}|{size}|{nanos}", path.display())
}

/// The file name of a key inside the cache folder.
pub fn file_name(key: &str) -> String {
    format!("{:016x}.mesh", fnv1a(key.as_bytes()))
}

/// The cache file of a model, for the current tessellator version.
pub fn entry_path(dir: &Path, path: &Path, size: u64, mtime: SystemTime) -> PathBuf {
    dir.join(file_name(&key_text(path, size, mtime, TESS_VERSION)))
}

/// Serialises meshes under `key`.
pub fn encode(key: &str, meshes: &[Mesh]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    out.extend_from_slice(&(key.len() as u32).to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(&(meshes.len() as u32).to_le_bytes());
    for m in meshes {
        out.extend_from_slice(&m.color);
        out.extend_from_slice(&(m.positions.len() as u32).to_le_bytes());
        for p in m.positions.iter().chain(m.normals.iter()) {
            for v in p {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.extend_from_slice(&(m.indices.len() as u32).to_le_bytes());
        for i in &m.indices {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    let sum = fnv1a(&out);
    out.extend_from_slice(&sum.to_le_bytes());
    out
}

/// Byte reader with bounds checks: every read says whether the data was there.
struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.b.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f32s(&mut self, n: usize) -> Option<Vec<[f32; 3]>> {
        let raw = self.take(n.checked_mul(12)?)?;
        Some((0..n).map(|i| [0, 4, 8].map(|k| f32_at(raw, i * 12 + k))).collect())
    }
}

/// The little-endian f32 at byte `at` (the caller checked the length).
fn f32_at(b: &[u8], at: usize) -> f32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&b[at..at + 4]);
    f32::from_le_bytes(a)
}

/// The little-endian u32 at byte `at` (the caller checked the length).
fn u32_at(b: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&b[at..at + 4]);
    u32::from_le_bytes(a)
}

/// Parses a cache file written by `encode` for `key`. None when anything is wrong (wrong magic,
/// version, key, checksum, truncated data, indices out of range).
pub fn decode(key: &str, bytes: &[u8]) -> Option<Vec<Mesh>> {
    let (found, meshes) = decode_keyed(bytes)?;
    (found == key).then_some(meshes)
}

/// Parses a file written by `encode` under whatever key it holds: the key text and the meshes. None when
/// anything is wrong (see `decode`). Used by the sidecar files, whose key is a header to be read.
pub fn decode_keyed(bytes: &[u8]) -> Option<(String, Vec<Mesh>)> {
    if bytes.len() < 8 {
        return None;
    }
    let (body, sum) = bytes.split_at(bytes.len() - 8);
    if fnv1a(body) != u64::from_le_bytes(sum.try_into().ok()?) {
        return None;
    }
    let mut r = Reader { b: body, at: 0 };
    if r.take(8)? != MAGIC || r.u32()? != FORMAT {
        return None;
    }
    let klen = r.u32()? as usize;
    let key = String::from_utf8(r.take(klen)?.to_vec()).ok()?;
    let count = r.u32()? as usize;
    let mut meshes = Vec::new();
    for _ in 0..count {
        let color: [u8; 4] = r.take(4)?.try_into().ok()?;
        let nv = r.u32()? as usize;
        let positions = r.f32s(nv)?;
        let normals = r.f32s(nv)?;
        let ni = r.u32()? as usize;
        let raw = r.take(ni.checked_mul(4)?)?;
        let indices: Vec<u32> = (0..ni).map(|i| u32_at(raw, i * 4)).collect();
        if indices.iter().any(|&i| i as usize >= nv) {
            return None;
        }
        meshes.push(Mesh {
            positions,
            normals,
            indices,
            color,
        });
    }
    if r.at != body.len() {
        return None;
    }
    Some((key, meshes))
}

/// Reads the entry of `key` from `dir`. None when there is no usable entry.
pub fn read(dir: &Path, key: &str) -> Option<Vec<Mesh>> {
    let bytes = std::fs::read(dir.join(file_name(key))).ok()?;
    decode(key, &bytes)
}

/// Writes the entry of `key` into `dir` (created when missing). The file is written under a temporary
/// name and renamed, so a reader never sees a half-written entry.
pub fn write(dir: &Path, key: &str, meshes: &[Mesh]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let name = file_name(key);
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, encode(key, meshes))?;
    std::fs::rename(&tmp, dir.join(name)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft_modelcache_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn tri(c: u8) -> Mesh {
        Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.5, -2.25, 0.125], [0.0, 3.0, f32::MIN_POSITIVE]],
            normals: vec![[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            indices: vec![0, 1, 2],
            color: [c, 2, 3, 255],
        }
    }

    fn t(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn round_trip_keeps_every_value_bit_for_bit() {
        let dir = temp_dir("rt");
        let meshes = vec![tri(9), Mesh::default()];
        let key = key_text(Path::new("/models/R.step"), 42, t(100), TESS_VERSION);
        write(&dir, &key, &meshes).unwrap();
        assert_eq!(read(&dir, &key), Some(meshes));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn key_changes_with_mtime_size_path_and_tessellator_version() {
        let p = Path::new("/models/R.step");
        let base = key_text(p, 42, t(100), 1);
        assert_ne!(base, key_text(p, 42, t(101), 1), "mtime");
        assert_ne!(base, key_text(p, 43, t(100), 1), "size");
        assert_ne!(base, key_text(p, 42, t(100), 2), "tessellator version");
        assert_ne!(base, key_text(Path::new("/models/S.step"), 42, t(100), 1), "path");
        assert_ne!(file_name(&base), file_name(&key_text(p, 42, t(101), 1)));
        // An entry written under one key is not read under another.
        let dir = temp_dir("keys");
        write(&dir, &base, &[tri(1)]).unwrap();
        let other = key_text(p, 42, t(101), 1);
        assert!(read(&dir, &other).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_truncated_or_foreign_entries_are_ignored() {
        let key = key_text(Path::new("/m/a.wrl"), 1, t(5), TESS_VERSION);
        let good = encode(&key, &[tri(7)]);
        assert!(decode(&key, &good).is_some());
        // A flipped byte fails the checksum.
        let mut flipped = good.clone();
        flipped[30] ^= 0xff;
        assert!(decode(&key, &flipped).is_none());
        // Truncated file.
        assert!(decode(&key, &good[..good.len() - 9]).is_none());
        assert!(decode(&key, &[]).is_none());
        // An old layout version (magic or format changed) is refused even with a valid checksum.
        let mut old = good[..good.len() - 8].to_vec();
        old[8..12].copy_from_slice(&(FORMAT + 1).to_le_bytes());
        let sum = fnv1a(&old);
        old.extend_from_slice(&sum.to_le_bytes());
        assert!(decode(&key, &old).is_none());
        // A file of another kind in the folder is not read.
        assert!(decode(&key, b"ISO-10303-21;\nHEADER;\nENDSEC;\n").is_none());
    }

    #[test]
    fn index_out_of_range_is_refused() {
        let key = "k";
        let mut m = tri(1);
        m.indices = vec![0, 1, 7];
        let bytes = encode(key, &[m]);
        assert!(decode(key, &bytes).is_none());
    }

    #[test]
    fn a_rewritten_entry_replaces_the_old_one() {
        let dir = temp_dir("replace");
        let key = key_text(Path::new("/m/b.step"), 3, t(9), TESS_VERSION);
        write(&dir, &key, &[tri(1)]).unwrap();
        write(&dir, &key, &[tri(2), tri(3)]).unwrap();
        assert_eq!(read(&dir, &key).map(|m| m.len()), Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_disk_cache_is_off_in_tests_unless_a_folder_is_given() {
        // cfg(test) builds never pick the person's cache folder.
        assert!(default_dir().is_none() || std::env::var_os("PCBCRAFT_CACHE_DIR").is_some());
    }
}
