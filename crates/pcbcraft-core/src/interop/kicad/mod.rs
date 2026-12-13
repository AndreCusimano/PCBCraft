//! KiCad text formats. Clean-room: written from the public file-format documentation
//! (KiCad developer docs, "File Formats"), and checked on files read at runtime from a local KiCad
//! installation when present — no KiCad code, and KiCad's own libraries are never copied into the repo.
//! Units: KiCad files are in millimetres; schematics use mm too (PCBCraft sheets use 10-mil units:
//! 1 unit = 0.254 mm). The Y axis of KiCad symbols points up, of schematics/boards down.

pub mod export;
pub mod fp;
pub mod import_plan;
pub mod libsource;
pub mod libtable;
pub mod pcb;
pub mod project;
pub mod sch;
pub mod sym;
pub mod to_library;
pub mod wks;
pub mod write_lib;
pub mod write_pcb;
pub mod write_sch;

/// mm → PCBCraft schematic units (10 mil).
pub const MM_PER_SCH_UNIT: f64 = 0.254;

/// Where a local KiCad installation keeps its stock libraries (macOS app bundle, Linux, Windows);
/// the first existing folder, or None. Override with the `KICAD_SHARED_DIR` environment variable.
pub fn shared_dir() -> Option<std::path::PathBuf> {
    if let Ok(d) = std::env::var("KICAD_SHARED_DIR") {
        let p = std::path::PathBuf::from(d);
        if p.exists() {
            return Some(p);
        }
    }
    [
        "/Applications/KiCad/KiCad.app/Contents/SharedSupport",
        "/usr/share/kicad",
        "/usr/local/share/kicad",
        "C:\\Program Files\\KiCad\\9.0\\share\\kicad",
        "C:\\Program Files\\KiCad\\8.0\\share\\kicad",
    ]
    .iter()
    .map(std::path::PathBuf::from)
    .find(|p| p.join("symbols").exists() || p.join("footprints").exists())
}

/// Hashes a KiCad uuid (text) to the u64 used as a PCBCraft uid: FNV-1a 64 of the trimmed text, never 0.
/// Schematic readers give a symbol `Part.uid = uuid_hash(symbol uuid)`; the board reader and the project
/// import give `Footprint.sch_uid = uuid_hash(last element of the footprint's (path ...))`.
pub fn uuid_hash(uuid: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in uuid.trim().as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // 40 bits: the uid space the rest of the program uses (higher bits mark instance copies of
    // repeated sheets, see `netlist::hier`).
    let h = h & ((1u64 << 40) - 1);
    if h == 0 {
        1
    } else {
        h
    }
}
