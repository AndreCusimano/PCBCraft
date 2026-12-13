//! Page settings of a schematic sheet (format 22). A sheet takes its page settings (U, grid origin, snap
//! distance, font, block corner, frame, zones, margin, block visibility) from its project's sheet template;
//! `PageOverrides` holds the values the person set on this sheet. Every `None` follows the template, and
//! a project without a template counts as the built-in `SheetTemplate::default()`.

use super::ux::{FrameStyle, GridOrigin, SheetTemplate, TbAnchor};
use serde::{Deserialize, Serialize};

/// The values a sheet overrides on its template. `None` = the template's value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageOverrides {
    /// Size of one U in mm (see `SheetTemplate::unit_mm`).
    pub unit_mm: Option<f32>,
    /// Where the grid starts on the paper (see `SheetTemplate::grid_origin`).
    pub grid_origin: Option<GridOrigin>,
    /// Reach of the electrical hotspots, sheet units (see `SheetTemplate::snap_distance`).
    pub snap_distance: Option<f32>,
    /// Default font of the texts: "" (default) or "Mono".
    pub font: Option<String>,
    /// Corner of the sheet the title block sits in (see `SheetTemplate::sheet_corner`).
    pub sheet_corner: Option<TbAnchor>,
    /// Frame style (see `SheetTemplate::frame_style`).
    pub frame: Option<FrameStyle>,
    /// Zone columns and rows (see `SheetTemplate::zones_h` / `zones_v`).
    pub zones: Option<[u32; 2]>,
    /// Distance of the inner border line from the paper edge (see `SheetTemplate::margin`).
    pub margin: Option<f32>,
    /// Whether the title block is drawn and printed (shown when None).
    pub show_title_block: Option<bool>,
    /// Colour of the sheet border (see `SheetTemplate::border_color`).
    pub border_color: Option<[u8; 3]>,
}

impl PageOverrides {
    /// True when the sheet overrides nothing (it is not saved then).
    pub fn is_empty(&self) -> bool {
        *self == PageOverrides::default()
    }
}

/// Override-else-template: the value of one page setting for a sheet with overrides `ov` on `tpl`.
pub fn unit_mm(ov: &PageOverrides, tpl: &SheetTemplate) -> f32 {
    ov.unit_mm.unwrap_or(tpl.unit_mm)
}

pub fn grid_origin(ov: &PageOverrides, tpl: &SheetTemplate) -> GridOrigin {
    ov.grid_origin.unwrap_or(tpl.grid_origin)
}

pub fn snap_distance(ov: &PageOverrides, tpl: &SheetTemplate) -> f32 {
    ov.snap_distance.unwrap_or(tpl.snap_distance)
}

pub fn font(ov: &PageOverrides, tpl: &SheetTemplate) -> String {
    ov.font.clone().unwrap_or_else(|| tpl.font.clone())
}

pub fn sheet_corner(ov: &PageOverrides, tpl: &SheetTemplate) -> TbAnchor {
    ov.sheet_corner.unwrap_or(tpl.sheet_corner)
}

pub fn frame(ov: &PageOverrides, tpl: &SheetTemplate) -> FrameStyle {
    ov.frame.unwrap_or_else(|| tpl.frame_style())
}

/// Zone columns and rows.
pub fn zones(ov: &PageOverrides, tpl: &SheetTemplate) -> [u32; 2] {
    ov.zones.unwrap_or([tpl.zones_h, tpl.zones_v])
}

pub fn margin(ov: &PageOverrides, tpl: &SheetTemplate) -> Option<f32> {
    ov.margin.or(tpl.margin)
}

/// The colour of the sheet border: the override, else the template's; None = black (see `border_rgb`).
pub fn border_color(ov: &PageOverrides, tpl: &SheetTemplate) -> Option<[u8; 3]> {
    ov.border_color.or(tpl.border_color)
}

/// The sheet border colour when neither the sheet nor its template sets one (the dark grey of earlier builds).
pub const DEFAULT_BORDER: [u8; 3] = [0x30, 0x30, 0x30];

/// The colour the sheet border is drawn in: `border_color`, else `DEFAULT_BORDER`.
pub fn border_rgb(ov: &PageOverrides, tpl: &SheetTemplate) -> [u8; 3] {
    border_color(ov, tpl).unwrap_or(DEFAULT_BORDER)
}

/// Whether the title block is drawn (a template's block is shown unless the sheet hides it).
pub fn show_title_block(ov: &PageOverrides) -> bool {
    ov.show_title_block.unwrap_or(true)
}

/// The template a sheet works with: `tpl` with every override of `ov` applied. The block's origin corner is
/// kept where the template has it, so moving the block to another corner of the sheet moves no coordinate.
pub fn apply(tpl: &SheetTemplate, ov: &PageOverrides) -> SheetTemplate {
    let mut t = tpl.clone();
    t.unit_mm = unit_mm(ov, tpl);
    t.grid_origin = grid_origin(ov, tpl);
    t.snap_distance = snap_distance(ov, tpl);
    t.font = font(ov, tpl);
    t.origin = Some(tpl.origin());
    t.sheet_corner = sheet_corner(ov, tpl);
    t.frame = Some(frame(ov, tpl));
    let [cols, rows] = zones(ov, tpl);
    t.zones_h = cols;
    t.zones_v = rows;
    t.margin = margin(ov, tpl);
    t.border_color = border_color(ov, tpl);
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tpl() -> SheetTemplate {
        SheetTemplate {
            unit_mm: 1.27,
            grid_origin: GridOrigin::Center,
            snap_distance: 6.0,
            font: "Mono".into(),
            ..SheetTemplate::default()
        }
    }

    #[test]
    fn no_override_follows_the_template() {
        let (t, ov) = (tpl(), PageOverrides::default());
        assert!(ov.is_empty());
        assert_eq!(unit_mm(&ov, &t), 1.27);
        assert_eq!(grid_origin(&ov, &t), GridOrigin::Center);
        assert_eq!(snap_distance(&ov, &t), 6.0);
        assert_eq!(font(&ov, &t), "Mono");
        assert_eq!(sheet_corner(&ov, &t), t.sheet_corner);
        assert_eq!(frame(&ov, &t), t.frame_style());
        assert_eq!(zones(&ov, &t), [t.zones_h, t.zones_v]);
        assert_eq!(margin(&ov, &t), t.margin);
        assert!(show_title_block(&ov));
        assert_eq!(border_rgb(&ov, &t), DEFAULT_BORDER, "no colour anywhere: the default dark grey");
    }

    #[test]
    fn an_override_wins_and_the_rest_follow() {
        let t = tpl();
        let ov = PageOverrides {
            unit_mm: Some(2.54),
            snap_distance: Some(2.0),
            font: Some(String::new()),
            ..PageOverrides::default()
        };
        assert!(!ov.is_empty());
        assert_eq!(unit_mm(&ov, &t), 2.54);
        assert_eq!(snap_distance(&ov, &t), 2.0);
        assert_eq!(font(&ov, &t), "", "an override to the default font is still an override");
        assert_eq!(grid_origin(&ov, &t), GridOrigin::Center);
    }

    #[test]
    fn apply_puts_every_override_into_the_copy_and_keeps_the_template() {
        let t = tpl();
        let ov = PageOverrides {
            grid_origin: Some(GridOrigin::BottomRight),
            sheet_corner: Some(TbAnchor::TopLeft),
            frame: Some(FrameStyle::Simple),
            zones: Some([3, 2]),
            margin: Some(20.0),
            ..PageOverrides::default()
        };
        let a = apply(&t, &ov);
        assert_eq!(a.grid_origin, GridOrigin::BottomRight);
        assert_eq!(a.sheet_corner, TbAnchor::TopLeft);
        assert_eq!(a.frame_style(), FrameStyle::Simple);
        assert_eq!((a.zones_h, a.zones_v), (3, 2));
        assert_eq!(a.margin, Some(20.0));
        assert_eq!(a.unit_mm, 1.27, "not overridden: the template's");
        assert_eq!(t.grid_origin, GridOrigin::Center, "the template itself is not changed");
    }

    #[test]
    fn moving_the_block_keeps_its_coordinate_origin() {
        // A template saved before format 15 has no origin: it followed the sheet corner.
        let mut t = tpl();
        t.origin = None;
        t.sheet_corner = TbAnchor::BottomRight;
        let a = apply(
            &t,
            &PageOverrides {
                sheet_corner: Some(TbAnchor::TopLeft),
                ..PageOverrides::default()
            },
        );
        assert_eq!(a.sheet_corner, TbAnchor::TopLeft);
        assert_eq!(a.origin(), TbAnchor::BottomRight, "the coordinates still count from the old corner");
    }

    #[test]
    fn a_hidden_title_block_is_an_override_of_true() {
        let ov = PageOverrides {
            show_title_block: Some(false),
            ..PageOverrides::default()
        };
        assert!(!show_title_block(&ov));
        assert!(show_title_block(&PageOverrides::default()));
    }

    #[test]
    fn a_template_saved_before_format_22_reads_the_old_snap_and_font() {
        let t: SheetTemplate = serde_json::from_str(r#"{"paper": "A3"}"#).unwrap();
        assert_eq!(t.snap_distance, 4.0);
        assert_eq!(t.font, "");
        assert_eq!(t.paper, "A3");
    }

    #[test]
    fn overrides_read_from_partial_json_and_an_empty_one_is_empty() {
        let back: PageOverrides = serde_json::from_str(r#"{"unit_mm": 2.54, "show_title_block": false}"#).unwrap();
        assert_eq!(back.unit_mm, Some(2.54));
        assert_eq!(back.show_title_block, Some(false));
        assert!(serde_json::from_str::<PageOverrides>("{}").unwrap().is_empty());
    }
}
