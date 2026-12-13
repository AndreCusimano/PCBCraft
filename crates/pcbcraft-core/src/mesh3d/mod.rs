//! 3D meshes: loaders for model files and generators for the board and component
//! bodies. The renderer draws `Mesh`es. Units mm, z up, board top at z = 0.

pub mod board_cache;
pub mod build;
pub mod collide;
pub mod load;
pub mod model_cache;
pub mod model_paths;
pub mod sidecar;
pub mod text3d;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    /// One normal per position (same length), unit length.
    pub normals: Vec<[f32; 3]>,
    /// Triangles, counter-clockwise seen from outside.
    pub indices: Vec<u32>,
    /// RGBA.
    pub color: [u8; 4],
}

impl Mesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Axis-aligned bounds (min, max).
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for p in &self.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }
}
