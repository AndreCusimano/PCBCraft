//! STEP (ISO 10303-21 exchange files, AP203/AP214/AP242 B-rep geometry) → triangle meshes.
//! Clean-room: from the public ISO 10303-21 file syntax and the public descriptions of the geometry
//! entities (ADVANCED_FACE, PLANE, CYLINDRICAL_SURFACE, B_SPLINE_SURFACE_WITH_KNOTS, ...). No code
//! from other programs. Used for footprint 3D models, assembly items and reading back our STEP output.

pub mod nurbs;
pub mod p21;
pub mod tess;

use crate::interop::Imported;
use crate::mesh3d::Mesh;

/// Reads a STEP file into meshes (mm, the file's own axes; one mesh per colour/solid).
/// `tol_mm` is the chordal tolerance of the tessellation.
pub fn load(text: &str, tol_mm: f64) -> Result<Imported<Vec<Mesh>>, String> {
    let file = p21::parse(text)?;
    tess::tessellate(&file, tol_mm)
}

/// Version of the tessellation (STEP reader and tessellator output). The disk cache of model meshes
/// (`mesh3d::model_cache`) keys its entries by it: bump it whenever `load`, `tess` or `nurbs` change
/// the meshes they produce, so stale cached meshes are rebuilt.
pub const TESS_VERSION: u32 = 1;
