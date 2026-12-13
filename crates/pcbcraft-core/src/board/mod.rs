//! Board analysis that the editor, DRC, routing and outputs share: copper connectivity and
//! ratsnest, and the board turned into polygons per layer.

#[cfg(any(test, feature = "test-support"))]
pub mod bench;
pub mod conn_planes;
pub mod conn_pours;
pub mod conn_ties;
pub mod connectivity;
pub mod drag_seg;
pub mod drag_shove;
pub mod edit_tracks;
pub mod geom2d;
pub mod gloss;
pub mod hdi;
pub mod impedance;
pub mod impwidth;
pub mod length;
pub mod maskpaste;
pub mod net_info;
pub mod padgeom;
pub mod panel;
pub mod place2;
pub mod placement;
pub mod planes;
pub mod pour;
pub mod prim;
pub mod shield;
pub mod spatial;
pub mod stackup_ops;
pub mod stitching;
pub mod swap;
pub mod teardrop;
pub mod testpoint;
pub mod track_merge;
pub mod vertex_edit;
pub mod xsignals;
