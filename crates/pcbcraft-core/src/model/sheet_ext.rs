//! Schematic object settings added in format 38: locking,
//! wire and bus widths and colours, junction size, selective No ERC, collapsed notes, line styles and fill colours of
//! graphics, and local overrides of a part's pins. Every default matches how older files behaved.

use super::PinType;
use serde::{Deserialize, Serialize};

pub use super::board_ext::is_false;

/// Width of a wire or bus line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineWidth {
    Smallest,
    /// The width every wire had before format 38.
    #[default]
    Small,
    Medium,
    Large,
}

impl LineWidth {
    pub const ALL: [LineWidth; 4] = [LineWidth::Smallest, LineWidth::Small, LineWidth::Medium, LineWidth::Large];

    /// Name shown in Properties.
    pub fn name(self) -> &'static str {
        match self {
            LineWidth::Smallest => "Smallest",
            LineWidth::Small => "Small",
            LineWidth::Medium => "Medium",
            LineWidth::Large => "Large",
        }
    }

    /// How many times the standard (Small) stroke the line is drawn.
    pub fn factor(self) -> f32 {
        match self {
            LineWidth::Smallest => 0.5,
            LineWidth::Small => 1.0,
            LineWidth::Medium => 2.0,
            LineWidth::Large => 3.0,
        }
    }

    pub fn is_small(&self) -> bool {
        *self == LineWidth::Small
    }
}

/// Size of a junction dot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum JunctionSize {
    Small,
    /// The size every junction had before format 38.
    #[default]
    Medium,
    Large,
}

impl JunctionSize {
    pub const ALL: [JunctionSize; 3] = [JunctionSize::Small, JunctionSize::Medium, JunctionSize::Large];

    pub fn name(self) -> &'static str {
        match self {
            JunctionSize::Small => "Small",
            JunctionSize::Medium => "Medium",
            JunctionSize::Large => "Large",
        }
    }

    /// Dot radius relative to the standard (Medium) one.
    pub fn factor(self) -> f32 {
        match self {
            JunctionSize::Small => 0.6,
            JunctionSize::Medium => 1.0,
            JunctionSize::Large => 1.5,
        }
    }

    pub fn is_medium(&self) -> bool {
        *self == JunctionSize::Medium
    }
}

/// Dash pattern of a graphic's outline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

impl LineStyle {
    pub const ALL: [LineStyle; 3] = [LineStyle::Solid, LineStyle::Dashed, LineStyle::Dotted];

    pub fn name(self) -> &'static str {
        match self {
            LineStyle::Solid => "Solid",
            LineStyle::Dashed => "Dashed",
            LineStyle::Dotted => "Dotted",
        }
    }
}

/// Settings every schematic graphic has (`SchDrawing`): lock, outline style, fill colour, transparency.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DrawExt {
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(default)]
    pub line_style: LineStyle,
    /// Fill colour of a filled shape; None = the line colour (as before format 38).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_color: Option<[u8; 3]>,
    /// The fill is drawn half see-through.
    #[serde(default, skip_serializing_if = "is_false")]
    pub transparent: bool,
}

impl DrawExt {
    pub fn is_default(&self) -> bool {
        *self == DrawExt::default()
    }
}

/// A local change to one pin of a placed part (the library symbol is not changed): hidden or shown, and its
/// electrical type. None = as the symbol says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinOverride {
    /// The pin's number in the symbol.
    pub number: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io: Option<PinType>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_old_behaviour() {
        assert!(LineWidth::default().is_small());
        assert_eq!(LineWidth::default().factor(), 1.0);
        assert!(JunctionSize::default().is_medium());
        assert_eq!(JunctionSize::default().factor(), 1.0);
        assert_eq!(LineStyle::default(), LineStyle::Solid);
        assert!(DrawExt::default().is_default());
    }
}
