//! Vector plotting: a schematic sheet or a board layer set turned into device-independent
//! drawing primitives in millimetres, which `pdf` and `svg` write out. Used for prints and docs.

use crate::model::{Layer, Pcb, Sheet};
use crate::util::overbar;

#[path = "plot_board.rs"]
mod board_plot;
#[path = "plot_font.rs"]
pub mod font;
#[path = "plot_sheet.rs"]
mod sheet_plot;

/// Colour as RGB bytes.
pub type Rgb = [u8; 3];

/// Horizontal anchor of a text (`Text::anchor`, `label`).
pub const LEFT: u8 = 0;
pub const CENTER_H: u8 = 1;
pub const RIGHT: u8 = 2;
/// Vertical anchor used by `label`: top of the text box, middle, or bottom.
pub const TOP: u8 = 0;
pub const MIDDLE: u8 = 1;
pub const BOTTOM: u8 = 2;

#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    Line {
        a: [f64; 2],
        b: [f64; 2],
        width: f64,
        color: Rgb,
    },
    /// Stroked open or closed path (round caps and joins).
    Polyline {
        pts: Vec<[f64; 2]>,
        width: f64,
        color: Rgb,
        closed: bool,
    },
    /// Solid filled polygon (no outline).
    Polygon {
        pts: Vec<[f64; 2]>,
        color: Rgb,
    },
    /// Solid area with holes: the first ring is the outline, the rest are cutouts (even-odd fill).
    Compound {
        rings: Vec<Vec<[f64; 2]>>,
        color: Rgb,
    },
    /// Circle: filled in `color`, or stroked with `width`.
    Circle {
        c: [f64; 2],
        r: f64,
        width: f64,
        color: Rgb,
        filled: bool,
    },
    /// Text. `pos` is the baseline point of the text's start (`anchor` 0 left, 1 centre, 2 right
    /// of it); `size` is the font size (em) in mm; `rot` turns the text about `pos` in degrees,
    /// with the same sense as the page (y grows downwards).
    Text {
        pos: [f64; 2],
        text: String,
        size: f64,
        color: Rgb,
        anchor: u8,
        rot: f64,
    },
    /// A picture: the box with its top-left corner `at` and size `size` (mm), and the picture as JPEG bytes of
    /// `px` pixels, already turned to its place in the box.
    Image {
        at: [f64; 2],
        size: [f64; 2],
        jpeg: Vec<u8>,
        px: [u32; 2],
    },
}

/// One page: size in mm and its primitives (y grows downwards, origin top-left).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Page {
    pub size: [f64; 2],
    pub prims: Vec<Prim>,
}

/// The schematic sheet as a page (paper size from the sheet, frame and title block included).
pub fn plot_sheet(sheet: &Sheet, name: &str) -> Page {
    plot_sheet_tb(sheet, name, None)
}

/// The schematic sheet with the project's title block (`sheet::title_block`) when `tb` is given.
pub fn plot_sheet_tb(sheet: &Sheet, name: &str, tb: Option<&crate::sheet_geom::title_block::TbSource>) -> Page {
    let (w, h) = sheet.paper_size_mm();
    Page {
        size: [w as f64, h as f64],
        prims: sheet_plot::sheet_prims(sheet, name, tb),
    }
}

/// The board layers (in the given order, later on top) as a page the size of the board + margin.
pub fn plot_board(pcb: &Pcb, layers: &[Layer], mirror: bool) -> Page {
    board_plot::board_page(pcb, layers, mirror)
}

/// The layers `plot_board` prints when none are named: the copper, the overlays, the outline,
/// the multi-layer objects and the keep-outs, bottom first.
pub fn default_layers(pcb: &Pcb) -> Vec<Layer> {
    let mut out = vec![Layer::Bottom];
    let mut mids: Vec<Layer> = pcb.stackup.copper_layers().into_iter().filter(|l| matches!(l, Layer::Mid(_))).collect();
    mids.sort();
    out.extend(mids);
    out.extend([
        Layer::Top,
        Layer::MultiLayer,
        Layer::BottomOverlay,
        Layer::TopOverlay,
        Layer::Mechanical(1),
        Layer::KeepOut,
        Layer::AssemblyTop,
        Layer::AssemblyBottom,
    ]);
    out
}

/// A colour as it prints on white: the bright editor colours (yellow, silver, cyan) are darkened
/// so they stay visible on paper.
pub fn print_color(c: Rgb) -> Rgb {
    let lum = (0.299 * c[0] as f64 + 0.587 * c[1] as f64 + 0.114 * c[2] as f64) / 255.0;
    if lum > 0.6 {
        c.map(|v| (v as f64 * 0.6).round() as u8)
    } else {
        c
    }
}

/// The page in black and white: every colour becomes its grey level (luminance).
pub fn to_mono(page: &mut Page) {
    for p in &mut page.prims {
        let color = match p {
            Prim::Line { color, .. }
            | Prim::Polyline { color, .. }
            | Prim::Polygon { color, .. }
            | Prim::Compound { color, .. }
            | Prim::Circle { color, .. }
            | Prim::Text { color, .. } => color,
            // A picture keeps its own colours.
            Prim::Image { .. } => continue,
        };
        let lum = (0.299 * color[0] as f64 + 0.587 * color[1] as f64 + 0.114 * color[2] as f64).round() as u8;
        *color = [lum; 3];
    }
}

/// The page in shades of grey: each colour keeps half of its saturation (its luminance is the other half).
pub fn to_grey(page: &mut Page) {
    for p in &mut page.prims {
        let color = match p {
            Prim::Line { color, .. }
            | Prim::Polyline { color, .. }
            | Prim::Polygon { color, .. }
            | Prim::Compound { color, .. }
            | Prim::Circle { color, .. }
            | Prim::Text { color, .. } => color,
            Prim::Image { .. } => continue,
        };
        let lum = 0.299 * color[0] as f64 + 0.587 * color[1] as f64 + 0.114 * color[2] as f64;
        *color = color.map(|v| (0.5 * v as f64 + 0.5 * lum).round() as u8);
    }
}

/// The page placed on a paper of `paper` mm (width, height): scaled by `scale` (1.0 = 100 %) or, when
/// None, fitted inside the margins; centred on the paper. Lengths and text sizes scale with it.
pub fn fit_to_paper(page: &Page, paper: [f64; 2], margin: f64, scale: Option<f64>) -> Page {
    let [cw, ch] = page.size;
    let s = match scale {
        Some(s) => s,
        None => {
            let fw = (paper[0] - 2.0 * margin) / cw.max(f64::MIN_POSITIVE);
            let fh = (paper[1] - 2.0 * margin) / ch.max(f64::MIN_POSITIVE);
            fw.min(fh).max(0.0)
        }
    };
    let (ox, oy) = ((paper[0] - cw * s) / 2.0, (paper[1] - ch * s) / 2.0);
    let pt = |p: &[f64; 2]| [ox + p[0] * s, oy + p[1] * s];
    let pts = |v: &[[f64; 2]]| v.iter().map(pt).collect::<Vec<_>>();
    let prims = page
        .prims
        .iter()
        .map(|p| match p {
            Prim::Line { a, b, width, color } => Prim::Line {
                a: pt(a),
                b: pt(b),
                width: width * s,
                color: *color,
            },
            Prim::Polyline { pts: v, width, color, closed } => Prim::Polyline {
                pts: pts(v),
                width: width * s,
                color: *color,
                closed: *closed,
            },
            Prim::Polygon { pts: v, color } => Prim::Polygon { pts: pts(v), color: *color },
            Prim::Compound { rings, color } => Prim::Compound {
                rings: rings.iter().map(|r| pts(r)).collect(),
                color: *color,
            },
            Prim::Circle { c, r, width, color, filled } => Prim::Circle {
                c: pt(c),
                r: r * s,
                width: width * s,
                color: *color,
                filled: *filled,
            },
            Prim::Text {
                pos,
                text,
                size,
                color,
                anchor,
                rot,
            } => Prim::Text {
                pos: pt(pos),
                text: text.clone(),
                size: size * s,
                color: *color,
                anchor: *anchor,
                rot: *rot,
            },
            Prim::Image { at, size, jpeg, px } => Prim::Image {
                at: pt(at),
                size: [size[0] * s, size[1] * s],
                jpeg: jpeg.clone(),
                px: *px,
            },
        })
        .collect();
    Page { size: paper, prims }
}

/// Turns `v` about the origin by `deg` degrees (the sense of `sheet::rot_deg_v`: y grows downwards).
pub fn rot_pt(v: [f64; 2], deg: f64) -> [f64; 2] {
    let (s, c) = deg.to_radians().sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

/// Adds a text whose box is anchored at `pos`: `ha` picks the horizontal anchor (LEFT, CENTER_H,
/// RIGHT) and `va` the vertical one (TOP, MIDDLE, BOTTOM). The result is a `Prim::Text` whose
/// `pos` is the baseline point. `rot` turns the text about `pos`.
#[allow(clippy::too_many_arguments)]
pub fn label(out: &mut Vec<Prim>, pos: [f64; 2], text: &str, size: f64, ha: u8, va: u8, rot: f64, color: Rgb) {
    // Distance from the anchor to the baseline, along the text's own "down" direction.
    let dy = match va {
        TOP => 0.75 * size,
        MIDDLE => 0.36 * size,
        _ => -0.2 * size,
    };
    let off = rot_pt([0.0, dy], rot);
    let base = [pos[0] + off[0], pos[1] + off[1]];
    // Overbar notation (`crate::util::overbar`): the plain text, and a line over each run of barred
    // characters, placed with the same advances, anchor and turn as the text.
    let (shown, marks) = overbar::split(text);
    if !overbar::has_marks(text) || !marks.iter().any(|&m| m) {
        out.push(Prim::Text {
            pos: base,
            text: shown,
            size,
            color,
            anchor: ha,
            rot,
        });
        return;
    }
    let mut cum = vec![0.0];
    for c in shown.chars() {
        let last = *cum.last().unwrap_or(&0.0);
        cum.push(last + font::char_width_em(c) * size);
    }
    let total = cum.last().copied().unwrap_or(0.0);
    let start = match ha {
        CENTER_H => -total / 2.0,
        RIGHT => -total,
        _ => 0.0,
    };
    let bar = f64::from(overbar::BAR_THICKNESS);
    let (top, width) = (-(0.78 + bar / 2.0) * size, bar * size);
    for (a, b) in overbar::runs(&marks) {
        let (x0, x1) = (start + cum[a], start + cum[b]);
        let p0 = rot_pt([x0, top], rot);
        let p1 = rot_pt([x1, top], rot);
        out.push(Prim::Line {
            a: [base[0] + p0[0], base[1] + p0[1]],
            b: [base[0] + p1[0], base[1] + p1[1]],
            width,
            color,
        });
    }
    out.push(Prim::Text {
        pos: base,
        text: shown,
        size,
        color,
        anchor: ha,
        rot,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, demo_workspace, DocKind};

    #[test]
    fn a4_sheet_page_is_landscape_297_by_210() {
        let sheet = Sheet::default();
        let page = plot_sheet(&sheet, "Test");
        assert_eq!(page.size, [297.0, 210.0]);
        assert!(!page.prims.is_empty(), "the frame alone draws something");
    }

    #[test]
    fn demo_sheet_draws_its_parts_and_labels() {
        let ws = demo_workspace();
        let DocKind::Sheet(s) = &ws.projects[1].docs[0].kind else {
            panic!("first document is a schematic")
        };
        let page = plot_sheet(s, "DemoBoard");
        let texts = page
            .prims
            .iter()
            .filter(|p| matches!(p, Prim::Text { text, .. } if text == "R1" || text == "OUT"))
            .count();
        assert!(texts >= 2, "designator R1 and the OUT labels are there ({texts})");
        let lines = page.prims.iter().filter(|p| matches!(p, Prim::Polyline { .. })).count();
        assert!(lines >= 10, "wires and symbol graphics are drawn ({lines})");
    }

    #[test]
    fn board_page_is_extent_plus_margin() {
        let pcb = demo_pcb();
        let page = plot_board(&pcb, &default_layers(&pcb), false);
        let (w, h) = pcb.board_size();
        assert!((page.size[0] - (w.mm64() + 10.0)).abs() < 1e-6);
        assert!((page.size[1] - (h.mm64() + 10.0)).abs() < 1e-6);
    }

    #[test]
    fn print_colour_darkens_only_bright_colours() {
        assert_eq!(print_color([0x00, 0x00, 0xff]), [0x00, 0x00, 0xff]);
        let yellow = print_color([0xff, 0xff, 0x00]);
        assert!(yellow[0] < 200 && yellow[2] == 0);
    }

    #[test]
    fn rot_pt_turns_a_quarter_turn_like_the_editor() {
        let v = rot_pt([1.0, 0.0], 90.0);
        assert!(v[0].abs() < 1e-12 && (v[1] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn overbar_text_is_plain_with_one_line_per_barred_run() {
        let mut out = Vec::new();
        let black = [0, 0, 0];
        label(&mut out, [10.0, 10.0], "D\\T\\R\\ x", 2.0, LEFT, TOP, 0.0, black);
        let texts: Vec<&String> = out
            .iter()
            .filter_map(|p| match p {
                Prim::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["DTR x"]);
        let lines: Vec<&Prim> = out.iter().filter(|p| matches!(p, Prim::Line { .. })).collect();
        assert_eq!(lines.len(), 1, "DTR is one run");
        if let Prim::Line { a, b, width, .. } = lines[0] {
            // Above the baseline (smaller y), from the start of D to the end of R.
            // The text's baseline for a top anchor at y 10 is 0.75 em lower.
            let baseline = 10.0 + 0.75 * 2.0;
            assert!(a[1] < baseline - 0.7 * 2.0 && b[1] < baseline - 0.7 * 2.0, "{a:?} {b:?}");
            assert!((a[0] - 10.0).abs() < 1e-9 && b[0] > a[0] + 2.0 * 0.5, "{a:?} {b:?}");
            assert!((width - 0.07 * 2.0).abs() < 1e-9);
        }
        // Two runs: two lines.
        let mut two = Vec::new();
        label(&mut two, [0.0, 0.0], "C\\S\\_A\\", 2.0, LEFT, TOP, 0.0, [0, 0, 0]);
        assert_eq!(two.iter().filter(|p| matches!(p, Prim::Line { .. })).count(), 2);
    }
}

#[cfg(test)]
mod mono_tests {
    use super::*;

    #[test]
    fn black_and_white_turns_every_colour_into_a_grey() {
        let mut page = Page {
            size: [10.0, 10.0],
            prims: vec![
                Prim::Line {
                    a: [0.0, 0.0],
                    b: [1.0, 1.0],
                    width: 0.1,
                    color: [255, 0, 0],
                },
                Prim::Text {
                    pos: [0.0, 0.0],
                    text: "x".into(),
                    size: 1.0,
                    color: [0, 0, 255],
                    anchor: LEFT,
                    rot: 0.0,
                },
            ],
        };
        to_mono(&mut page);
        for p in &page.prims {
            let c = match p {
                Prim::Line { color, .. } | Prim::Text { color, .. } => *color,
                _ => panic!("kind changed"),
            };
            assert!(c[0] == c[1] && c[1] == c[2], "grey: {c:?}");
        }
        assert_eq!(page.prims.len(), 2, "no primitive is added or lost");
    }
}
