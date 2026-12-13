//! The board meshes (board, copper, silk, mask and component bodies, `build::assembly_named_with`)
//! shared by every 3D view of the app: the board's view 3 and each assembly that holds the board build
//! them once. The key is the board's content, the model context and the models generation, so an edit,
//! a variant change or a model file that finished loading builds again, and nothing else does.

use super::build::{assembly_named_with, NamedMesh};
use super::model_paths::{models_generation, ModelContext};
use crate::model::Pcb;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

/// Boards kept (the most recently used first out of the list are dropped).
const KEEP: usize = 8;

static CACHE: Mutex<Vec<(u64, Arc<Vec<NamedMesh>>)>> = Mutex::new(Vec::new());
thread_local! {
    /// Builds done on this thread (the UI thread; for the tests).
    static BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Hash of everything of `pcb` (its saved form): two boards with the same content have the same meshes.
pub fn content_key(pcb: &Pcb) -> u64 {
    let mut h = DefaultHasher::new();
    serde_json::to_vec(pcb).unwrap_or_default().hash(&mut h);
    h.finish()
}

fn key_of(pcb: &Pcb, ctx: &ModelContext) -> u64 {
    let mut h = DefaultHasher::new();
    // A non-blocking build skips the models still being read: it is not the same as a blocking one.
    (content_key(pcb), ctx.fingerprint(), models_generation(), ctx.nonblocking).hash(&mut h);
    h.finish()
}

/// The meshes of `pcb` with the models of `ctx`, built at most once per key.
pub fn board_meshes(pcb: &Pcb, ctx: &ModelContext) -> Arc<Vec<NamedMesh>> {
    let key = key_of(pcb, ctx);
    if let Ok(mut c) = CACHE.lock() {
        if let Some(i) = c.iter().position(|(k, _)| *k == key) {
            let e = c.remove(i);
            let m = e.1.clone();
            c.push(e);
            return m;
        }
    }
    let m = Arc::new(assembly_named_with(pcb, ctx));
    BUILDS.with(|b| b.set(b.get() + 1));
    if let Ok(mut c) = CACHE.lock() {
        c.push((key, m.clone()));
        let n = c.len();
        if n > KEEP {
            c.drain(..n - KEEP);
        }
    }
    m
}

/// Number of builds so far on this thread.
pub fn builds() -> u64 {
    BUILDS.with(std::cell::Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_board_is_built_once_and_an_edit_builds_again() {
        let mut pcb = Pcb {
            grid: crate::units::Nm::from_mm(0.0777),
            ..Pcb::default()
        };
        let ctx = ModelContext::default();
        let a = board_meshes(&pcb, &ctx);
        let b = board_meshes(&pcb.clone(), &ctx);
        assert!(Arc::ptr_eq(&a, &b), "a second view of the same board shares the meshes");
        pcb.grid = crate::units::Nm::from_mm(0.123);
        let c = board_meshes(&pcb, &ctx);
        assert!(!Arc::ptr_eq(&a, &c), "an edit builds again");
    }
}
