//! PCBCraft core: data model, connectivity, design rules, routing, outputs and file exchange. No GUI.

pub mod board;
pub mod drc;
pub mod edit_ops;
pub mod file_cache;
pub mod history;
pub mod interop;
pub mod lib_docs;
pub mod lib_edit;
pub mod library;
pub mod library_models;
pub mod library_ops;
pub mod library_set;
pub mod mesh3d;
pub mod model;
pub mod netlist;
pub mod output;
pub mod part_derive;
pub mod part_types;
pub mod pcb_geom;
pub mod power_ports;
pub mod project;
pub mod route;
pub mod sheet_geom;
pub mod units;
pub mod util;
pub mod wizard;
