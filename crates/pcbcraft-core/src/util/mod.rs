pub mod inflate;
pub mod overbar;
pub mod package;
pub mod reveal;
pub mod tar;
pub mod zip;

pub use reveal::reveal_in_file_manager;
pub mod fonts;
pub mod pick;

/// The app's name: its config dir and default Documents folder.
pub const APP_NAME: &str = "PCBCraft";
