//! Exchange with other EDA tools. Readers turn files into the
//! PCBCraft model and report what they could not convert; writers do the reverse.

pub mod dxf;
pub mod gerber_read;
pub mod idf;
pub mod kicad;
pub mod sexpr;
pub mod step;

/// A converted value with the warnings collected on the way (unsupported objects, guesses).
#[derive(Clone, Debug, Default)]
pub struct Imported<T> {
    pub value: T,
    pub warnings: Vec<String>,
}

impl<T> Imported<T> {
    pub fn new(value: T) -> Self {
        Imported { value, warnings: vec![] }
    }
}
