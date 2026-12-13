//! Footprint texts on the board: the texts a footprint carries (`FootprintDef::texts`), placed with the footprint on
//! their layers, with `.Designator` and `.Value` filled in from the placed part. The 2D view, the 3D view and the
//! plots share `on_layer`; the designator text itself is not listed here (it sets the designator's default look, see
//! `text_style::designator_style_fp`). Texts are drawn as they are, not mirrored on a bottom part; a turn is the
//! footprint's turn plus the text's own, in the sense the pads turn.

use super::geom::side_layer;
use crate::model::{expand_placeholders, Footprint, FpTextKind, Layer, Pcb, TextStyle};

/// A footprint text as it sits on the board: its board layer, anchor point (mm, y down), the text with its
/// placeholders filled in, height (mm), turn (degrees) and look.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardText {
    pub layer: Layer,
    pub at: [f64; 2],
    pub text: String,
    pub height: f64,
    pub rot_deg: f32,
    pub style: Option<TextStyle>,
}

/// Turns the footprint-local point `v` (mm) to the board (mm), as the footprint is placed: flipped for a bottom part,
/// turned by its rotation, moved to its origin. The same transform as `geom::fx`, in f64.
pub fn at_mm(f: &Footprint, v: [f64; 2]) -> [f64; 2] {
    let v = if f.bottom { [-v[0], v[1]] } else { v };
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    let p = [f.pos[0].mm64(), f.pos[1].mm64()];
    [p[0] + v[0] * c - v[1] * s, p[1] + v[0] * s + v[1] * c]
}

/// The texts of the placed footprints that are drawn on board layer `layer`, placeholders filled in.
pub fn on_layer(pcb: &Pcb, layer: Layer) -> Vec<BoardText> {
    let mut out = vec![];
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for t in &def.texts {
            if t.kind() == FpTextKind::Designator || side_layer(f, t.layer) != layer || !f.text_shown(&t.text) {
                continue;
            }
            out.push(BoardText {
                layer,
                at: at_mm(f, [t.pos[0].mm64(), t.pos[1].mm64()]),
                text: expand_placeholders(&t.text, &f.designator, &f.comment),
                height: t.height.mm64(),
                rot_deg: f.rot_deg + t.rot_deg,
                style: t.style.clone(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FootprintDef, FpText, Layer};
    use crate::pcb_geom::geom;
    use crate::units::Nm;

    fn fp(x: f64, y: f64, rot: f32, bottom: bool) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            footprint: "T".into(),
            designator: "R7".into(),
            comment: "10k".into(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            rot_deg: rot,
            bottom,
            uid: 1,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    #[test]
    fn placement_matches_the_footprint_transform_of_the_2d_view() {
        for (rot, bottom) in [(0.0, false), (90.0, false), (30.0, false), (45.0, true)] {
            let f = fp(10.0, 5.0, rot, bottom);
            let v = [1.25, -0.5];
            let want = geom::fx(&f, emath::vec2(v[0] as f32, v[1] as f32));
            let got = at_mm(&f, v);
            assert!(
                (got[0] - want.x as f64).abs() < 1e-4 && (got[1] - want.y as f64).abs() < 1e-4,
                "rot {rot} bottom {bottom}: {got:?} vs {want:?}"
            );
        }
    }

    #[test]
    fn texts_go_to_their_board_side_and_fill_the_placeholders() {
        let mut def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        def.texts.push(FpText {
            layer: Layer::TopOverlay,
            pos: [Nm::ZERO; 2],
            text: "[.Designator] = .Value".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        });
        def.texts.push(FpText {
            layer: Layer::Mechanical(13),
            pos: [Nm::ZERO; 2],
            text: ".Designator".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        });
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert("T".into(), def);
        pcb.footprints.push(fp(0.0, 0.0, 0.0, true));
        // The bottom part's top-overlay text is on the bottom overlay; the designator text is not listed.
        assert!(on_layer(&pcb, Layer::TopOverlay).is_empty());
        let bottom = on_layer(&pcb, Layer::BottomOverlay);
        assert_eq!(bottom.len(), 1);
        assert_eq!(bottom[0].text, "[R7] = 10k");
        assert!(
            on_layer(&pcb, Layer::Mechanical(13)).is_empty(),
            "the designator text is the designator, not a text"
        );
    }

    #[test]
    fn a_text_turns_with_its_footprint_and_its_own_turn() {
        let mut def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        def.texts.push(FpText {
            layer: Layer::TopOverlay,
            pos: [Nm::ZERO; 2],
            text: "X".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 30.0,
            style: None,
        });
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert("T".into(), def);
        pcb.footprints.push(fp(0.0, 0.0, 60.0, false));
        let t = on_layer(&pcb, Layer::TopOverlay);
        assert_eq!(t[0].rot_deg, 90.0);
    }
}
