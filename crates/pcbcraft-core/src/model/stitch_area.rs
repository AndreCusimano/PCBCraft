//! Stitching areas (Tools > Via Stitching/Shielding > Add Stitching to Net): a polygon of the board whose
//! vias of one net were placed on a grid by the stitching tool. The area is saved with the board
//! (`Pcb::stitch_areas`); each via it made names it (`Via::stitch_area`), so the area is selected, moved,
//! locked, edited and deleted as one object and its vias are made again when a parameter changes
//! (`board::stitching::regenerate`). No format change: both lists default to empty / None.

use super::board_ext::is_false;
use super::{Anchor, Layer, NetId, Pcb, ViaStack};
use crate::units::{Nm, Pt};
use serde::{Deserialize, Serialize};

/// One stitching area and the parameters its vias are made with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StitchArea {
    /// Board-unique id the member vias name (`Via::stitch_area`); never reused on the board.
    pub id: u32,
    /// The area (board nm, closed polygon). An area made without Constrain Area holds the board outline.
    pub outline: Vec<Pt>,
    /// True when the area was made without Constrain Area (the whole board).
    #[serde(default, skip_serializing_if = "is_false")]
    pub whole_board: bool,
    pub net: NetId,
    /// Pitch of the via grid.
    pub grid: Nm,
    /// Shift of the lattice from its anchor point (Offset X / Y, board nm).
    #[serde(default)]
    pub offset: Pt,
    /// Every other row shifted by half a pitch (the rows stay one Grid apart).
    #[serde(default)]
    pub stagger: bool,
    /// "Anchor pattern to": the point of the outline's bounding box a lattice node sits on (plus `offset`).
    /// None = off: the top-left corner. No format change: missing = None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Anchor>,
    /// Default Via/Pad Clearance: the least gap from a stitching via to tracks, pads, other vias and the copper of
    /// other nets (the clearance rule wins when it asks for more).
    pub clearance: Nm,
    /// Min Boundary Clearance: the gap kept from the area's outline.
    #[serde(default)]
    pub boundary_clearance: Nm,
    /// Via style of the vias made.
    pub dia: Nm,
    pub hole: Nm,
    #[serde(default, skip_serializing_if = "ViaStack::is_simple")]
    pub stack: ViaStack,
    /// Drill pair (copper span) of the vias.
    #[serde(default = "top_layer")]
    pub from: Layer,
    #[serde(default = "bottom_layer")]
    pub to: Layer,
    /// Via template the vias follow (`Stackup::via_templates`, by name); None = Custom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Solder mask: tenting forced on the top / bottom side (else the rules decide).
    #[serde(default)]
    pub tented: [bool; 2],
    /// Protected from moves and edits; the vias made are locked as well.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
}

fn top_layer() -> Layer {
    Layer::Top
}

fn bottom_layer() -> Layer {
    Layer::Bottom
}

impl Default for StitchArea {
    fn default() -> Self {
        StitchArea {
            id: 0,
            outline: vec![],
            whole_board: false,
            net: NetId::NONE,
            grid: Nm::from_mm(2.0),
            offset: [Nm::ZERO; 2],
            stagger: true,
            anchor: None,
            clearance: Nm::from_mm(0.127),
            boundary_clearance: Nm::ZERO,
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            stack: ViaStack::Simple,
            from: Layer::Top,
            to: Layer::Bottom,
            template: None,
            tented: [false; 2],
            locked: false,
        }
    }
}

impl Pcb {
    /// Index in `stitch_areas` of the area with `id`.
    pub fn stitch_area_index(&self, id: u32) -> Option<usize> {
        self.stitch_areas.iter().position(|a| a.id == id)
    }

    /// An id no stitching area of the board has (one above the largest).
    pub fn next_stitch_id(&self) -> u32 {
        self.stitch_areas.iter().map(|a| a.id).max().unwrap_or(0) + 1
    }

    /// Indices of the vias of stitching area `id`.
    pub fn stitch_vias(&self, id: u32) -> Vec<usize> {
        self.vias
            .iter()
            .enumerate()
            .filter(|(_, v)| v.stitch_area == Some(id))
            .map(|(i, _)| i)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Via;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn stitch_area_and_member_vias_round_trip_through_json() {
        let mut pcb = Pcb::default();
        let net = pcb.add_net("GND", "Default");
        let area = StitchArea {
            id: 7,
            outline: vec![mm(10.0, 30.0), mm(40.0, 30.0), mm(40.0, 50.0), mm(10.0, 50.0)],
            net,
            grid: Nm::from_mm(1.5),
            offset: mm(0.25, 0.5),
            stagger: false,
            clearance: Nm::from_mm(0.3),
            boundary_clearance: Nm::from_mm(0.2),
            dia: Nm::from_mm(0.5),
            hole: Nm::from_mm(0.25),
            stack: ViaStack::TopMidBottom {
                top: Nm::from_mm(0.5),
                mid: Nm::from_mm(0.45),
                bottom: Nm::from_mm(0.5),
            },
            template: Some("Through".into()),
            tented: [true, false],
            locked: true,
            ..Default::default()
        };
        pcb.stitch_areas.push(area.clone());
        pcb.vias.push(Via {
            pos: mm(12.0, 32.0),
            net,
            stitch_area: Some(7),
            ..Default::default()
        });
        pcb.vias.push(Via {
            pos: mm(1.0, 1.0),
            ..Default::default()
        });
        let json = serde_json::to_string(&pcb).unwrap();
        let back: Pcb = serde_json::from_str(&json).unwrap();
        assert_eq!(back.stitch_areas, vec![area]);
        assert_eq!(back.vias[0].stitch_area, Some(7));
        assert_eq!(back.vias[1].stitch_area, None);
        assert_eq!(back.stitch_area_index(7), Some(0));
        assert_eq!(back.stitch_vias(7), vec![0]);
        assert_eq!(back.next_stitch_id(), 8);
        // A plain via writes no stitch_area key, so files without areas are unchanged.
        let plain = serde_json::to_string(&back.vias[1]).unwrap();
        assert!(!plain.contains("stitch_area"), "{plain}");
    }

    #[test]
    fn a_board_saved_before_stitching_areas_loads_with_none() {
        let pcb = Pcb::default();
        let mut v = serde_json::to_value(&pcb).unwrap();
        v.as_object_mut().unwrap().remove("stitch_areas");
        let back: Pcb = serde_json::from_value(v).unwrap();
        assert!(back.stitch_areas.is_empty());
        assert_eq!(back.next_stitch_id(), 1);
        let via: Via = serde_json::from_str(r#"{"pos":[0,0],"dia":600000,"hole":300000}"#).unwrap();
        assert_eq!(via.stitch_area, None);
    }
}
