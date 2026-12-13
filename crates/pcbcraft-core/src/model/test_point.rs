//! Test points: the built-in schematic symbol "Test Point" (`TEST_POINT`, one pin, placed from the Power drop-down of
//! the schematic tool bar) and the board footprints Update PCB makes for it.
//!
//! A board test point is an ordinary footprint with one SMD pad "1". Its definition is generated from its name, so
//! the shape and size of a test point are the footprint it uses: "TP-Round-1.00" (round, 1.00 mm diameter),
//! "TP-Square-1.00" or "TP-Rect-1.50x1.00" (width x height, mm). `builtin_footprint` makes the definition for any
//! such name, so the board, the library lookup and older files all find it, and Gerber, DRC, 3D, pick-and-place and
//! connectivity see a plain pad. The side is the footprint's side (`Footprint::bottom`). The pad has the solder mask
//! open and no paste.
//!
//! Texts: on the schematic a new test point shows its designator and hides its comment (the net name,
//! `Part::hide_comment`, `new_part_hides_comment`); on the board it is the other way round: the generated definition
//! hides the designator (`FootprintDef::show_designator`) and carries a `.Value` text (the comment = the net name) on
//! the top overlay, which a bottom test point shows on the bottom overlay. A board keeps its own copy of a definition
//! (`Pcb::fp_defs`), so these are only the defaults of a definition new to the board: a later Update PCB keeps what the
//! user set.

use super::{FootprintDef, FpText, Layer, PadDef, PadLayers, PadMask, PadShape, VALUE_TOKEN};
use crate::units::Nm;

/// Name of the built-in test point symbol.
pub const TEST_POINT: &str = "Test Point";

/// Designator prefix of a test point.
pub const PREFIX: &str = "TP";

/// The footprint a new test point gets on the board: round, 1.00 mm.
pub const DEFAULT_FOOTPRINT: &str = "TP-Round-1.00";

/// Height of the net name text on the overlay (mm).
pub const NAME_HEIGHT_MM: f64 = 0.8;

/// Whether a part of `symbol` placed on a sheet starts with its comment hidden: a test point shows its designator
/// and not its net name.
pub fn new_part_hides_comment(symbol: &str) -> bool {
    symbol == TEST_POINT
}

/// Smallest and largest pad side (mm).
pub const MIN_MM: f64 = 0.1;
pub const MAX_MM: f64 = 20.0;

/// The copper shape of a board test point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TpShape {
    Round,
    Square,
    Rect,
}

impl TpShape {
    pub const ALL: [TpShape; 3] = [TpShape::Round, TpShape::Square, TpShape::Rect];

    /// The name in the Properties combo.
    pub fn label(self) -> &'static str {
        match self {
            TpShape::Round => "Round",
            TpShape::Square => "Square",
            TpShape::Rect => "Rectangle",
        }
    }
}

/// Shape and size of a board test point: `w` x `h` mm (both the diameter for a round one, the side for a square).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TpSpec {
    pub shape: TpShape,
    pub w: f64,
    pub h: f64,
}

impl Default for TpSpec {
    fn default() -> Self {
        TpSpec {
            shape: TpShape::Round,
            w: 1.0,
            h: 1.0,
        }
    }
}

fn clamp(v: f64) -> f64 {
    // Kept to the hundredth of a millimetre the name carries.
    (v.clamp(MIN_MM, MAX_MM) * 100.0).round() / 100.0
}

impl TpSpec {
    /// The same spec with its sizes in range and, for a round or square one, one size.
    pub fn normalized(self) -> TpSpec {
        let w = clamp(self.w);
        let h = if self.shape == TpShape::Rect { clamp(self.h) } else { w };
        TpSpec { shape: self.shape, w, h }
    }

    /// The footprint name of this spec ("TP-Round-1.00", "TP-Square-1.00", "TP-Rect-1.50x1.00").
    pub fn name(self) -> String {
        let s = self.normalized();
        match s.shape {
            TpShape::Round => format!("TP-Round-{:.2}", s.w),
            TpShape::Square => format!("TP-Square-{:.2}", s.w),
            TpShape::Rect => format!("TP-Rect-{:.2}x{:.2}", s.w, s.h),
        }
    }

    /// The spec a footprint name stands for, if it is a test point footprint name.
    pub fn parse(name: &str) -> Option<TpSpec> {
        let rest = name.strip_prefix("TP-")?;
        let (shape, size) = rest.split_once('-')?;
        let num = |t: &str| t.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0);
        let spec = match shape {
            "Round" => TpSpec {
                shape: TpShape::Round,
                w: num(size)?,
                h: num(size)?,
            },
            "Square" => TpSpec {
                shape: TpShape::Square,
                w: num(size)?,
                h: num(size)?,
            },
            "Rect" => {
                let (w, h) = size.split_once('x')?;
                TpSpec {
                    shape: TpShape::Rect,
                    w: num(w)?,
                    h: num(h)?,
                }
            }
            _ => return None,
        };
        // Only the canonical spelling is a test point name, so a name stands for one definition.
        (spec.name() == name).then_some(spec)
    }

    /// The footprint definition: one SMD pad "1" on the top copper (a bottom test point is the footprint flipped),
    /// mask open, no paste; the courtyard is the pad and 0.25 mm around it. The designator is hidden and the comment
    /// (the net name) is written on the top overlay just above the courtyard.
    pub fn def(self) -> FootprintDef {
        let s = self.normalized();
        let size = [Nm::from_mm(s.w), Nm::from_mm(s.h)];
        let pad = PadDef {
            number: "1".into(),
            pos: [Nm::ZERO; 2],
            size,
            shape: if s.shape == TpShape::Round { PadShape::Round } else { PadShape::Rect },
            hole: Nm::ZERO,
            layers: PadLayers::Top,
            rot_deg: 0.0,
            paste: false,
            mask_expansion: Nm::ZERO,
            mask: PadMask::Exposed,
            ..Default::default()
        };
        let (hx, hy) = (s.w / 2.0 + 0.25, s.h / 2.0 + 0.25);
        let description = match s.shape {
            TpShape::Round => format!("Test point, round {:.2} mm", s.w),
            TpShape::Square => format!("Test point, square {:.2} mm", s.w),
            TpShape::Rect => format!("Test point, rectangle {:.2} x {:.2} mm", s.w, s.h),
        };
        FootprintDef {
            name: s.name(),
            description,
            prefix: PREFIX.into(),
            pads: vec![pad],
            courtyard: [[Nm::from_mm(-hx), Nm::from_mm(-hy)], [Nm::from_mm(hx), Nm::from_mm(hy)]],
            show_designator: false,
            texts: vec![FpText {
                layer: Layer::TopOverlay,
                pos: [Nm::ZERO, Nm::from_mm(-(hy + 0.15 + NAME_HEIGHT_MM / 2.0))],
                text: VALUE_TOKEN.into(),
                height: Nm::from_mm(NAME_HEIGHT_MM),
                rot_deg: 0.0,
                style: None,
            }],
            ..FootprintDef::default()
        }
    }
}

/// Whether `name` is the name of a board test point footprint.
pub fn is_footprint(name: &str) -> bool {
    TpSpec::parse(name).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_only_the_canonical_spelling_parses() {
        for spec in [
            TpSpec {
                shape: TpShape::Round,
                w: 1.0,
                h: 1.0,
            },
            TpSpec {
                shape: TpShape::Square,
                w: 1.5,
                h: 1.5,
            },
            TpSpec {
                shape: TpShape::Rect,
                w: 2.0,
                h: 0.8,
            },
        ] {
            assert_eq!(TpSpec::parse(&spec.name()), Some(spec), "{}", spec.name());
        }
        assert_eq!(TpSpec::default().name(), DEFAULT_FOOTPRINT);
        assert_eq!(
            TpSpec {
                shape: TpShape::Rect,
                w: 1.5,
                h: 1.0
            }
            .name(),
            "TP-Rect-1.50x1.00"
        );
        for bad in ["TP-Round-1", "TP-Round-abc", "TP-Oval-1.00", "RES-0603", "TP-Rect-1.00", "TP-Round--1.00"] {
            assert!(TpSpec::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_round_or_square_spec_has_one_size_and_sizes_stay_in_range() {
        let s = TpSpec {
            shape: TpShape::Square,
            w: 1.234,
            h: 7.0,
        }
        .normalized();
        assert_eq!((s.w, s.h), (1.23, 1.23));
        let r = TpSpec {
            shape: TpShape::Rect,
            w: 0.0,
            h: 100.0,
        }
        .normalized();
        assert_eq!((r.w, r.h), (MIN_MM, MAX_MM));
    }

    #[test]
    fn the_definition_is_one_smd_pad_with_open_mask_and_no_paste() {
        let d = TpSpec {
            shape: TpShape::Rect,
            w: 1.5,
            h: 1.0,
        }
        .def();
        assert_eq!(d.name, "TP-Rect-1.50x1.00");
        assert_eq!(d.prefix, "TP");
        assert_eq!(d.pads.len(), 1);
        let p = &d.pads[0];
        assert_eq!(p.number, "1");
        assert_eq!(p.shape, PadShape::Rect);
        assert_eq!(p.size, [Nm::from_mm(1.5), Nm::from_mm(1.0)]);
        assert_eq!(p.layers, PadLayers::Top);
        assert_eq!(p.hole, Nm::ZERO);
        assert!(!p.paste);
        assert_eq!(p.mask, PadMask::Exposed);
        let round = TpSpec::default().def();
        assert_eq!(round.pads[0].shape, PadShape::Round);
        assert_eq!(round.pads[0].size, [Nm::from_mm(1.0); 2]);
    }

    #[test]
    fn the_definition_hides_the_designator_and_writes_the_net_name_on_the_top_overlay() {
        let d = TpSpec::default().def();
        assert!(!d.show_designator, "the designator is hidden on the board");
        assert_eq!(d.texts.len(), 1);
        let t = &d.texts[0];
        assert_eq!(t.kind(), super::super::FpTextKind::Value, "the comment, which is the net name");
        assert_eq!(t.layer, Layer::TopOverlay);
        assert!(t.pos[1] < d.courtyard[0][1], "above the pad, clear of the courtyard");
    }

    #[test]
    fn only_a_test_point_part_starts_with_its_comment_hidden() {
        assert!(new_part_hides_comment(TEST_POINT));
        assert!(!new_part_hides_comment("Resistor"));
    }

    #[test]
    fn builtin_footprint_makes_any_test_point_definition() {
        let d = super::super::builtin_footprint("TP-Square-2.00").expect("generated");
        assert_eq!(d.pads[0].size, [Nm::from_mm(2.0); 2]);
        assert!(super::super::builtin_footprint("TP-Square-2").is_none());
    }
}
