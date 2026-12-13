//! Project as a set of documents: links between boards and the project's
//! stack-up / rules documents, the component lookup chain (project library → general libraries →
//! built-ins) and the general library store of reusable documents.

pub mod asm_embed;
pub mod assembly_ops;
pub mod channels;
pub mod files;
pub mod library_store;
pub mod libsync;
pub mod lookup;
pub mod params;
pub mod projlib_ops;
pub mod rules_doc;
pub mod stackup_doc;
pub mod store_ops;
pub mod sync;
pub mod template;
pub mod tools3d;
