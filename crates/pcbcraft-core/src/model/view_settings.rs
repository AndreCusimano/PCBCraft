//! Display settings of a board or a schematic sheet, saved with its document (View Configuration, the
//! layer bar and the view options). `None` on the document (old saves) means the editor's defaults.

use super::layer::Layer;
use serde::{Deserialize, Serialize};

/// The board editor's display settings (see `PcbState`; `WorkbenchApp::sync_view_settings` keeps them up to date).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PcbView {
    /// Layers whose visibility was set (layer bar, View Configuration > Layers, layer sets).
    pub visible: Vec<(Layer, bool)>,
    /// Layer colours that were changed, RGBA.
    pub colors: Vec<(Layer, [u8; 4])>,
    /// The layer the editor works on.
    pub layer: Option<Layer>,
    /// Object Visibility and transparency (0 solid .. 1 invisible), one per object kind.
    pub obj_vis: Vec<bool>,
    pub obj_alpha: Vec<f32>,
    /// The 3D Body rows (Top, Bottom): shown and colour.
    pub body_vis: [bool; 2],
    pub body_colors: Option<[[u8; 4]; 2]>,
    pub single_layer: bool,
    pub show_all_layers: bool,
    pub pad_numbers: bool,
    pub show_origin: bool,
    pub show_grid: bool,
    pub show_ratsnest: bool,
    pub show_violations: bool,
    /// Board view 3 (3D) rather than 2.
    pub view3d: bool,
    /// The board is viewed from the bottom.
    pub flip: bool,
}

impl Default for PcbView {
    fn default() -> Self {
        PcbView {
            visible: vec![],
            colors: vec![],
            layer: None,
            obj_vis: vec![],
            obj_alpha: vec![],
            body_vis: [true; 2],
            body_colors: None,
            single_layer: false,
            show_all_layers: false,
            pad_numbers: false,
            show_origin: true,
            show_grid: true,
            show_ratsnest: true,
            show_violations: true,
            view3d: false,
            flip: false,
        }
    }
}

/// The schematic editor's display settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetView {
    /// View Configuration > Object Visibility, one per object kind.
    pub obj_vis: Vec<bool>,
}
