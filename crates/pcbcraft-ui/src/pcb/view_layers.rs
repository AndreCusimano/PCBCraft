//! View Configuration > Layers: which layers a board lists, grouped the way the panel shows them.
//!
//! Sections, in order: the copper layers of the stack-up; the Top/Bottom rows (overlay, solder, paste,
//! courtyard, and 3D Body, which the panel draws because it is not a board layer); the other single layers;
//! the Mechanical layers. Always listed: the stack-up copper, every Top/Bottom row, the system layers
//! (Board Cutout, Keep-Out, Multi-Layer, Drill Guide, Drill Drawing) and Mechanical 1, the Board Shape.
//! Mechanical 2 to 16 are listed only when an object of the board or a placed footprint uses them, unless
//! "Show all Mechanical layers" is on.

use crate::model::*;
use crate::pcb_geom::geom::side_layer;
use std::collections::HashSet;

/// Top/Bottom rows, in the order of the panel: (type name, top layer, bottom layer).
pub const PAIRS: [(&str, Layer, Layer); 5] = [
    ("Overlay", Layer::TopOverlay, Layer::BottomOverlay),
    ("Assembly", Layer::AssemblyTop, Layer::AssemblyBottom),
    ("Solder", Layer::TopSolder, Layer::BottomSolder),
    ("Paste", Layer::TopPaste, Layer::BottomPaste),
    ("Courtyard", Layer::CourtyardTop, Layer::CourtyardBottom),
];

/// The 3D Body row, after the four pairs: the projections of the components' bodies, Top and Bottom side.
/// It has no board layer: its visibility and colour per side are in `PcbState`.
pub const BODY_ROW: &str = "3D Body";

/// Single layers listed under "Other", in the order of the panel.
pub const OTHER: [Layer; 7] = [
    Layer::BoardCutout,
    Layer::RouteToolPath,
    Layer::KeepOut,
    Layer::MultiLayer,
    Layer::Rooms,
    Layer::DrillGuide,
    Layer::DrillDrawing,
];

/// One Top/Bottom row: the type name and the layer on each side.
#[derive(Clone, Debug, PartialEq)]
pub struct PairRow {
    pub name: &'static str,
    pub top: Layer,
    pub bottom: Layer,
}

/// The layers the panel lists, by section.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerSections {
    pub copper: Vec<Layer>,
    pub pairs: Vec<PairRow>,
    pub other: Vec<Layer>,
    pub mechanical: Vec<Layer>,
}

/// Layers that hold at least one object of the board: tracks, vias, pads, footprint graphics and texts,
/// designators, board graphics, arcs, fills, regions, pours, texts, dimensions, rooms and keep-outs.
/// Pads and vias also count on the layers they touch: copper, paste (pads), solder (pads on that side) and
/// Multi-Layer (through pads and vias).
pub fn used_layers(pcb: &Pcb) -> HashSet<Layer> {
    let mut u = HashSet::new();
    let copper = pcb.stackup.copper_layers();
    for t in &pcb.tracks {
        u.insert(t.layer);
    }
    for v in &pcb.vias {
        let a = copper.iter().position(|l| *l == v.from);
        let b = copper.iter().position(|l| *l == v.to);
        if let (Some(a), Some(b)) = (a, b) {
            let (lo, hi) = (a.min(b), a.max(b));
            u.extend(copper[lo..=hi].iter().copied());
            if lo == 0 && hi + 1 == copper.len() {
                u.insert(Layer::MultiLayer);
            }
        }
    }
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in &def.pads {
            match pad.layers {
                PadLayers::Through => {
                    u.extend(copper.iter().copied());
                    u.insert(Layer::MultiLayer);
                    u.insert(side_layer(f, Layer::TopSolder));
                    u.insert(side_layer(f, Layer::BottomSolder));
                }
                PadLayers::Top | PadLayers::Bottom => {
                    let side = if pad.layers == PadLayers::Top { Layer::Top } else { Layer::Bottom };
                    u.insert(side_layer(f, side));
                    u.insert(side_layer(f, if side == Layer::Top { Layer::TopSolder } else { Layer::BottomSolder }));
                }
            }
            if pad.paste {
                let paste = if pad.layers == PadLayers::Bottom {
                    Layer::BottomPaste
                } else {
                    Layer::TopPaste
                };
                u.insert(side_layer(f, paste));
            }
        }
        for g in &def.graphics {
            u.insert(side_layer(f, g.layer()));
        }
        for t in &def.texts {
            u.insert(side_layer(f, t.layer));
        }
        if f.designator_shown(def) {
            u.insert(side_layer(f, Layer::TopOverlay));
        }
    }
    u.extend(pcb.texts.iter().map(|t| t.layer));
    u.extend(pcb.arcs.iter().map(|a| a.layer));
    u.extend(pcb.fills.iter().map(|a| a.layer));
    u.extend(pcb.regions.iter().map(|a| a.layer));
    u.extend(pcb.lines.iter().map(|a| a.layer));
    u.extend(pcb.dimensions.iter().map(|a| a.layer));
    if !pcb.rooms.is_empty() {
        u.insert(Layer::Rooms);
    }
    u.extend(pcb.pours.iter().map(|a| a.layer));
    for k in &pcb.keepouts {
        u.insert(k.layer.unwrap_or(Layer::KeepOut));
    }
    u
}

/// The sections of the Layers list of a board. `show_all` lists all sixteen Mechanical layers, not only the
/// used ones and Mechanical 1; the other sections do not change with it.
pub fn sections(pcb: &Pcb, show_all: bool) -> LayerSections {
    let used = used_layers(pcb);
    let shown = |l: Layer| show_all || l == Layer::Mechanical(1) || used.contains(&l);
    LayerSections {
        copper: pcb.stackup.copper_layers(),
        pairs: PAIRS
            .iter()
            .map(|(name, top, bottom)| PairRow {
                name,
                top: *top,
                bottom: *bottom,
            })
            .collect(),
        other: OTHER.to_vec(),
        mechanical: (1..=MAX_MECHANICAL_LAYERS).map(Layer::Mechanical).filter(|l| shown(*l)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::Nm;

    /// The demo workspace's board (it has footprints with pads and graphics).
    fn demo_board() -> Pcb {
        let ws = crate::model::demo_workspace();
        for p in &ws.projects {
            for d in &p.docs {
                if let DocKind::Pcb(b) = &d.kind {
                    return (**b).clone();
                }
            }
        }
        panic!("the demo workspace has a board");
    }

    #[test]
    fn mechanical_1_is_the_board_shape() {
        assert_eq!(Layer::Mechanical(1).name(), "Board Shape");
        assert_eq!(Layer::Mechanical(2).name(), "Mechanical 2");
        // the old name still reads as Mechanical 1
        assert_eq!(Layer::from_name("Mechanical 1"), Some(Layer::Mechanical(1)));
        assert_eq!(Layer::from_name("Board Shape"), Some(Layer::Mechanical(1)));
    }

    #[test]
    fn board_shape_and_body_have_their_default_colours() {
        use crate::pcb::{default_color, BOARD_SHAPE_COLOR, BODY_BOTTOM_COLOR, BODY_TOP_COLOR};
        assert_eq!(default_color(Layer::Mechanical(1)), BOARD_SHAPE_COLOR);
        assert_ne!(default_color(Layer::Mechanical(2)), BOARD_SHAPE_COLOR);
        assert_ne!(BODY_TOP_COLOR, BODY_BOTTOM_COLOR);
    }

    #[test]
    fn an_empty_board_lists_the_always_present_rows_and_mechanical_1_only() {
        let s = sections(&Pcb::default(), false);
        assert_eq!(s.copper, vec![Layer::Top, Layer::Bottom]);
        assert_eq!(s.pairs.len(), 5, "every Top/Bottom row is there");
        assert_eq!(
            s.pairs[0],
            PairRow {
                name: "Overlay",
                top: Layer::TopOverlay,
                bottom: Layer::BottomOverlay
            }
        );
        assert_eq!(s.other, OTHER.to_vec(), "the system layers are always there");
        assert_eq!(s.mechanical, vec![Layer::Mechanical(1)]);
    }

    #[test]
    fn extra_mechanical_layers_are_listed_only_when_used() {
        let mut pcb = Pcb::default();
        pcb.stackup = Stackup::with_copper_layers(4);
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Mid(1),
            width: Nm::from_mm(0.2),
            points: vec![[Nm::ZERO, Nm::ZERO], [Nm(1_000_000), Nm::ZERO]],
            net: NetId::NONE,
        });
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(5),
            a: [Nm::ZERO, Nm::ZERO],
            b: [Nm(1_000_000), Nm::ZERO],
            width: Nm::from_mm(0.1),
        });
        let s = sections(&pcb, false);
        assert_eq!(s.copper, vec![Layer::Top, Layer::Mid(1), Layer::Mid(2), Layer::Bottom]);
        assert_eq!(s.mechanical, vec![Layer::Mechanical(1), Layer::Mechanical(5)]);
        assert_eq!(s.pairs.len(), 5);
    }

    #[test]
    fn demo_board_lists_only_used_mechanical_layers() {
        let pcb = demo_board();
        let s = sections(&pcb, false);
        assert_eq!(s.copper, pcb.stackup.copper_layers());
        assert_eq!(s.mechanical[0], Layer::Mechanical(1));
        let used = used_layers(&pcb);
        for l in s.mechanical.iter().filter(|l| **l != Layer::Mechanical(1)) {
            assert!(used.contains(l), "{l:?} listed but unused");
        }
        assert!(s.mechanical.len() < MAX_MECHANICAL_LAYERS as usize, "not every Mechanical layer is used");
    }

    #[test]
    fn show_all_lists_every_mechanical_layer_and_nothing_else_changes() {
        let pcb = demo_board();
        let all = sections(&pcb, true);
        let used = sections(&pcb, false);
        assert_eq!(all.mechanical.len(), MAX_MECHANICAL_LAYERS as usize);
        assert_eq!(all.pairs, used.pairs);
        assert_eq!(all.other, used.other);
        assert_eq!(all.copper, used.copper);
    }

    #[test]
    fn a_keepout_on_every_layer_still_lists_the_keep_out_layer_under_other() {
        let mut pcb = Pcb::default();
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: None,
            outline: vec![],
            rules: Default::default(),
        });
        assert!(used_layers(&pcb).contains(&Layer::KeepOut));
        assert!(sections(&pcb, false).other.contains(&Layer::KeepOut));
    }
}
