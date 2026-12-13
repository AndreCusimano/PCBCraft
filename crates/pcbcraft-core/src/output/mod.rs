//! Manufacturing and documentation outputs. Each writer returns files as bytes
//! (`model::OutFile`); writing them to disk is the caller's job.

pub mod bom;
pub mod cam_compare;
pub mod drawing;
pub mod drill_doc;
pub mod dxf;
pub mod excellon;
pub mod gerber;
pub mod idf;
pub mod ipc2581;
pub mod ipc356;
pub mod job;
pub mod odbpp;
pub mod pdf;
pub mod plot;
pub mod print;
pub mod step;
pub mod step_embed;
pub mod stroke_font;
pub mod svg;
pub mod testpoints;
