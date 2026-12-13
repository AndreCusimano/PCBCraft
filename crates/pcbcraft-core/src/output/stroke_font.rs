//! A small single-stroke font for silkscreen and other plotted text (clean-room: every glyph is
//! drawn here from scratch). Each glyph is a list of polylines in a 0..1 x 0..1 box, y up. The
//! box is scaled to `0.6 * height` wide and `height` tall; characters advance by `0.8 * height`.
//! Lower-case letters reuse the capitals. Characters without a shape (and the space) only advance.

/// Where the text sits relative to its origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The origin is the left end of the baseline.
    Left,
    /// The origin is the centre of the text block (width and height).
    Center,
}

/// Glyph width as a fraction of the height.
pub const GLYPH_WIDTH: f64 = 0.6;
/// Distance from one character to the next as a fraction of the height.
pub const ADVANCE: f64 = 0.8;

use crate::util::overbar;

/// Polylines of one character in the 0..1 box (y up). Empty for the space and unknown characters.
pub fn glyph(c: char) -> &'static [&'static [(f32, f32)]] {
    let c = c.to_ascii_uppercase();
    match c {
        'A' => &[&[(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)], &[(0.2, 0.45), (0.8, 0.45)]],
        'B' => &[
            &[(0.0, 0.0), (0.0, 1.0), (0.75, 1.0), (0.9, 0.8), (0.75, 0.5), (0.0, 0.5)],
            &[(0.75, 0.5), (1.0, 0.25), (0.75, 0.0), (0.0, 0.0)],
        ],
        'C' => &[&[(1.0, 0.85), (0.8, 1.0), (0.2, 1.0), (0.0, 0.8), (0.0, 0.2), (0.2, 0.0), (0.8, 0.0), (1.0, 0.15)]],
        'D' => &[&[(0.0, 0.0), (0.0, 1.0), (0.6, 1.0), (1.0, 0.7), (1.0, 0.3), (0.6, 0.0), (0.0, 0.0)]],
        'E' => &[&[(1.0, 1.0), (0.0, 1.0), (0.0, 0.0), (1.0, 0.0)], &[(0.0, 0.5), (0.8, 0.5)]],
        'F' => &[&[(1.0, 1.0), (0.0, 1.0), (0.0, 0.0)], &[(0.0, 0.5), (0.8, 0.5)]],
        'G' => &[&[
            (1.0, 0.85),
            (0.8, 1.0),
            (0.2, 1.0),
            (0.0, 0.8),
            (0.0, 0.2),
            (0.2, 0.0),
            (0.8, 0.0),
            (1.0, 0.2),
            (1.0, 0.5),
            (0.55, 0.5),
        ]],
        'H' => &[&[(0.0, 0.0), (0.0, 1.0)], &[(1.0, 0.0), (1.0, 1.0)], &[(0.0, 0.5), (1.0, 0.5)]],
        'I' => &[&[(0.2, 1.0), (0.8, 1.0)], &[(0.5, 1.0), (0.5, 0.0)], &[(0.2, 0.0), (0.8, 0.0)]],
        'J' => &[&[(0.2, 1.0), (0.9, 1.0), (0.9, 0.2), (0.7, 0.0), (0.3, 0.0), (0.0, 0.2)]],
        'K' => &[&[(0.0, 0.0), (0.0, 1.0)], &[(1.0, 1.0), (0.0, 0.4)], &[(0.3, 0.6), (1.0, 0.0)]],
        'L' => &[&[(0.0, 1.0), (0.0, 0.0), (1.0, 0.0)]],
        'M' => &[&[(0.0, 0.0), (0.0, 1.0), (0.5, 0.4), (1.0, 1.0), (1.0, 0.0)]],
        'N' => &[&[(0.0, 0.0), (0.0, 1.0), (1.0, 0.0), (1.0, 1.0)]],
        'O' => &[&[
            (0.2, 0.0),
            (0.8, 0.0),
            (1.0, 0.2),
            (1.0, 0.8),
            (0.8, 1.0),
            (0.2, 1.0),
            (0.0, 0.8),
            (0.0, 0.2),
            (0.2, 0.0),
        ]],
        'P' => &[&[(0.0, 0.0), (0.0, 1.0), (0.8, 1.0), (1.0, 0.8), (1.0, 0.6), (0.8, 0.4), (0.0, 0.4)]],
        'Q' => &[
            &[
                (0.2, 0.0),
                (0.8, 0.0),
                (1.0, 0.2),
                (1.0, 0.8),
                (0.8, 1.0),
                (0.2, 1.0),
                (0.0, 0.8),
                (0.0, 0.2),
                (0.2, 0.0),
            ],
            &[(0.6, 0.3), (1.0, 0.0)],
        ],
        'R' => &[
            &[(0.0, 0.0), (0.0, 1.0), (0.8, 1.0), (1.0, 0.8), (1.0, 0.6), (0.8, 0.4), (0.0, 0.4)],
            &[(0.5, 0.4), (1.0, 0.0)],
        ],
        'S' => &[&[
            (1.0, 0.8),
            (0.8, 1.0),
            (0.2, 1.0),
            (0.0, 0.8),
            (0.0, 0.6),
            (0.2, 0.5),
            (0.8, 0.5),
            (1.0, 0.4),
            (1.0, 0.2),
            (0.8, 0.0),
            (0.2, 0.0),
            (0.0, 0.2),
        ]],
        'T' => &[&[(0.0, 1.0), (1.0, 1.0)], &[(0.5, 1.0), (0.5, 0.0)]],
        'U' => &[&[(0.0, 1.0), (0.0, 0.2), (0.2, 0.0), (0.8, 0.0), (1.0, 0.2), (1.0, 1.0)]],
        'V' => &[&[(0.0, 1.0), (0.5, 0.0), (1.0, 1.0)]],
        'W' => &[&[(0.0, 1.0), (0.25, 0.0), (0.5, 0.6), (0.75, 0.0), (1.0, 1.0)]],
        'X' => &[&[(0.0, 0.0), (1.0, 1.0)], &[(0.0, 1.0), (1.0, 0.0)]],
        'Y' => &[&[(0.0, 1.0), (0.5, 0.5), (1.0, 1.0)], &[(0.5, 0.5), (0.5, 0.0)]],
        'Z' => &[&[(0.0, 1.0), (1.0, 1.0), (0.0, 0.0), (1.0, 0.0)]],
        '0' => &[
            &[
                (0.2, 0.0),
                (0.8, 0.0),
                (1.0, 0.2),
                (1.0, 0.8),
                (0.8, 1.0),
                (0.2, 1.0),
                (0.0, 0.8),
                (0.0, 0.2),
                (0.2, 0.0),
            ],
            &[(0.8, 0.2), (0.2, 0.8)],
        ],
        '1' => &[&[(0.2, 0.8), (0.5, 1.0), (0.5, 0.0)], &[(0.2, 0.0), (0.8, 0.0)]],
        '2' => &[&[(0.0, 0.8), (0.2, 1.0), (0.8, 1.0), (1.0, 0.8), (1.0, 0.6), (0.0, 0.0), (1.0, 0.0)]],
        '3' => &[
            &[(0.0, 0.85), (0.2, 1.0), (0.8, 1.0), (1.0, 0.85), (1.0, 0.65), (0.8, 0.5), (0.3, 0.5)],
            &[(0.8, 0.5), (1.0, 0.35), (1.0, 0.15), (0.8, 0.0), (0.2, 0.0), (0.0, 0.15)],
        ],
        '4' => &[&[(0.75, 0.0), (0.75, 1.0), (0.0, 0.3), (1.0, 0.3)]],
        '5' => &[&[
            (1.0, 1.0),
            (0.0, 1.0),
            (0.0, 0.55),
            (0.7, 0.6),
            (1.0, 0.4),
            (1.0, 0.2),
            (0.8, 0.0),
            (0.2, 0.0),
            (0.0, 0.15),
        ]],
        '6' => &[&[
            (0.9, 0.95),
            (0.6, 1.0),
            (0.2, 0.9),
            (0.0, 0.5),
            (0.0, 0.15),
            (0.2, 0.0),
            (0.8, 0.0),
            (1.0, 0.2),
            (1.0, 0.4),
            (0.8, 0.55),
            (0.2, 0.55),
            (0.0, 0.4),
        ]],
        '7' => &[&[(0.0, 1.0), (1.0, 1.0), (0.4, 0.0)]],
        '8' => &[&[
            (0.2, 0.5),
            (0.0, 0.7),
            (0.0, 0.85),
            (0.2, 1.0),
            (0.8, 1.0),
            (1.0, 0.85),
            (1.0, 0.7),
            (0.8, 0.5),
            (0.2, 0.5),
            (0.0, 0.3),
            (0.0, 0.15),
            (0.2, 0.0),
            (0.8, 0.0),
            (1.0, 0.15),
            (1.0, 0.3),
            (0.8, 0.5),
        ]],
        '9' => &[&[
            (0.1, 0.05),
            (0.4, 0.0),
            (0.8, 0.1),
            (1.0, 0.5),
            (1.0, 0.85),
            (0.8, 1.0),
            (0.2, 1.0),
            (0.0, 0.8),
            (0.0, 0.6),
            (0.2, 0.45),
            (0.8, 0.45),
            (1.0, 0.6),
        ]],
        '-' => &[&[(0.1, 0.5), (0.9, 0.5)]],
        '_' => &[&[(0.0, 0.0), (1.0, 0.0)]],
        '.' => &[&[(0.45, 0.0), (0.55, 0.0), (0.55, 0.1), (0.45, 0.1), (0.45, 0.0)]],
        ',' => &[&[(0.55, 0.1), (0.45, -0.15)]],
        ':' => &[
            &[(0.45, 0.2), (0.55, 0.2), (0.55, 0.3), (0.45, 0.3), (0.45, 0.2)],
            &[(0.45, 0.7), (0.55, 0.7), (0.55, 0.8), (0.45, 0.8), (0.45, 0.7)],
        ],
        '/' => &[&[(0.0, 0.0), (1.0, 1.0)]],
        '(' => &[&[(0.7, 1.0), (0.4, 0.8), (0.3, 0.5), (0.4, 0.2), (0.7, 0.0)]],
        ')' => &[&[(0.3, 1.0), (0.6, 0.8), (0.7, 0.5), (0.6, 0.2), (0.3, 0.0)]],
        '+' => &[&[(0.1, 0.5), (0.9, 0.5)], &[(0.5, 0.1), (0.5, 0.9)]],
        '=' => &[&[(0.1, 0.35), (0.9, 0.35)], &[(0.1, 0.65), (0.9, 0.65)]],
        '#' => &[
            &[(0.35, 0.0), (0.35, 1.0)],
            &[(0.65, 0.0), (0.65, 1.0)],
            &[(0.1, 0.35), (0.9, 0.35)],
            &[(0.1, 0.65), (0.9, 0.65)],
        ],
        '%' => &[
            &[(0.0, 0.75), (0.25, 0.75), (0.25, 1.0), (0.0, 1.0), (0.0, 0.75)],
            &[(0.75, 0.0), (1.0, 0.0), (1.0, 0.25), (0.75, 0.25), (0.75, 0.0)],
            &[(0.0, 0.0), (1.0, 1.0)],
        ],
        '<' => &[&[(0.9, 1.0), (0.1, 0.5), (0.9, 0.0)]],
        '>' => &[&[(0.1, 1.0), (0.9, 0.5), (0.1, 0.0)]],
        _ => &[],
    }
}

/// Polylines of `text` in millimetres. `origin` is the anchor point in the caller's frame (y up for
/// Gerber output); `height_mm` is the cap height. Points are not rotated or mirrored.
pub fn text_strokes(text: &str, height_mm: f64, origin: [f64; 2], anchor: Anchor) -> Vec<Vec<[f64; 2]>> {
    let frac = match anchor {
        Anchor::Left => [0.0, 0.0],
        Anchor::Center => [0.5, 0.5],
    };
    text_strokes_at(text, height_mm, origin, frac, 0.0)
}

/// Polylines of `text` set against `origin` by a 3 x 3 anchor. `frac` is the point of the text block
/// that sits on the origin, as fractions of its width and height from the left and from the bottom
/// (`[0, 0]` the bottom left corner, `[0.5, 1]` the top centre). `skew` leans the glyphs: a point moves
/// right by `skew` times its height above the middle of the block (0 is upright; 0.2 is italic).
pub fn text_strokes_at(text: &str, height_mm: f64, origin: [f64; 2], frac: [f64; 2], skew: f64) -> Vec<Vec<[f64; 2]>> {
    text_block_strokes(text, height_mm, origin, frac, skew, 0.0)
}

/// Distance between the baselines of the lines of a multi-line text, as a fraction of its height.
pub const LINE_PITCH: f64 = 1.2;

/// Polylines of a text of one or more lines ("\n" breaks a line; a "\r" before it is dropped), set against
/// `origin` by `frac` as `text_strokes_at`. The lines go down one pitch apart (`LINE_PITCH`); `line_frac`
/// aligns them against each other (0 left, 0.5 centre, 1 right). A text with no break is one line, and
/// comes out exactly as `text_strokes_at` always drew it.
pub fn text_block_strokes(text: &str, height_mm: f64, origin: [f64; 2], frac: [f64; 2], skew: f64, line_frac: f64) -> Vec<Vec<[f64; 2]>> {
    let h = height_mm;
    let lines: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let widths: Vec<f64> = lines.iter().map(|l| line_width(l, h)).collect();
    let block_w = widths.iter().copied().fold(0.0_f64, f64::max);
    let pitch = LINE_PITCH * h;
    let block_h = (lines.len() - 1) as f64 * pitch + h;
    let (left, bottom) = (origin[0] - frac[0] * block_w, origin[1] - frac[1] * block_h);
    let top = bottom + block_h;
    let mut out = Vec::new();
    for (i, (line, w)) in lines.iter().zip(&widths).enumerate() {
        let x = left + line_frac * (block_w - w);
        // The glyphs of line `i` stand on this baseline (y up): the first line hangs from the top of the block.
        let y = top - h - i as f64 * pitch;
        out.extend(line_strokes(line, h, [x, y], skew));
    }
    out
}

/// Width of one line of `h` height: the advances of its characters, the last glyph's width added.
fn line_width(text: &str, h: f64) -> f64 {
    let (shown, _) = overbar::split(text);
    let count = shown.chars().count();
    if count == 0 {
        0.0
    } else {
        (count - 1) as f64 * ADVANCE * h + GLYPH_WIDTH * h
    }
}

/// The strokes of one line whose bottom left corner is `origin` (y up).
fn line_strokes(text: &str, h: f64, origin: [f64; 2], skew: f64) -> Vec<Vec<[f64; 2]>> {
    // Overbar notation (`crate::util::overbar`): the plain text, and a stroke above each run of barred
    // characters, 0.12 of the height over the cap line.
    let (shown, marks) = overbar::split(text);
    let glyph_w = GLYPH_WIDTH * h;
    let advance = ADVANCE * h;
    let mid = origin[1] + h / 2.0;
    let mut out = Vec::new();
    for (i, c) in shown.chars().enumerate() {
        let x0 = origin[0] + i as f64 * advance;
        for line in glyph(c) {
            out.push(
                line.iter()
                    .map(|&(gx, gy)| {
                        let y = origin[1] + gy as f64 * h;
                        [x0 + gx as f64 * glyph_w + skew * (y - mid), y]
                    })
                    .collect(),
            );
        }
    }
    for (a, b) in overbar::runs(&marks) {
        let y = origin[1] + (1.0 + 0.12) * h;
        let x_of = |i: usize, end: bool| origin[0] + i as f64 * advance + if end { glyph_w } else { 0.0 };
        let (x0, x1) = (x_of(a, false), x_of(b - 1, true));
        out.push(vec![[x0 + skew * (y - mid), y], [x1 + skew * (y - mid), y]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overbar_text_adds_one_stroke_per_barred_run_above_the_caps() {
        let plain = text_strokes_at("DTR", 1.0, [0.0, 0.0], [0.0, 0.0], 0.0);
        let barred = text_strokes_at("D\\T\\R\\", 1.0, [0.0, 0.0], [0.0, 0.0], 0.0);
        assert_eq!(barred.len(), plain.len() + 1, "one bar for the run");
        let bar = barred.last().unwrap();
        assert!(bar.iter().all(|p| p[1] > 1.0), "bar above the cap line");
        let two = text_strokes_at("C\\S\\_A", 1.0, [0.0, 0.0], [0.0, 0.0], 0.0);
        assert_eq!(two.len(), text_strokes_at("CS_A", 1.0, [0.0, 0.0], [0.0, 0.0], 0.0).len() + 1);
    }

    #[test]
    fn a_fraction_moves_the_block_and_a_skew_leans_it() {
        // "I" (a vertical stroke) 1 mm high: the bottom left fraction puts it up and right of the origin.
        let up = text_strokes_at("I", 1.0, [0.0, 0.0], [0.0, 0.0], 0.0);
        assert!(up.iter().flatten().all(|p| p[0] >= -1e-9 && p[1] >= -1e-9));
        // The top centre fraction hangs it below the origin, centred on x.
        let hung = text_strokes_at("I", 1.0, [0.0, 0.0], [0.5, 1.0], 0.0);
        assert!(hung.iter().flatten().all(|p| p[1] <= 1e-9 && p[1] >= -1.0 - 1e-9));
        // Leaning: the top of a stroke moves right of its foot.
        let lean = text_strokes_at("I", 1.0, [0.0, 0.0], [0.0, 0.0], 0.2);
        let (foot, top) = lean.iter().flatten().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])));
        let x_at = |y: f64| {
            lean.iter()
                .flatten()
                .filter(|p| (p[1] - y).abs() < 1e-9)
                .map(|p| p[0])
                .next()
                .expect("a point at that height")
        };
        assert!(x_at(top) > x_at(foot), "the top leans right");
        // And the centred fraction matches the classic centre anchor.
        assert_eq!(
            text_strokes_at("AB", 1.0, [3.0, 4.0], [0.5, 0.5], 0.0),
            text_strokes("AB", 1.0, [3.0, 4.0], Anchor::Center)
        );
    }

    #[test]
    fn every_supported_character_has_strokes_except_space() {
        let chars: Vec<char> = ('A'..='Z').chain('a'..='z').chain('0'..='9').chain("-_.,:/()+=#%<>".chars()).collect();
        for c in chars {
            assert!(!glyph(c).is_empty(), "no glyph for {c:?}");
        }
        assert!(glyph(' ').is_empty());
        assert!(glyph('\u{e9}').is_empty());
    }

    #[test]
    fn glyph_points_stay_in_the_cell() {
        for c in ('A'..='Z').chain('0'..='9') {
            for line in glyph(c) {
                for &(x, y) in line.iter() {
                    assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y), "{c}: ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn text_block_advances_and_centres() {
        // "AB" at height 1: glyph 0.6 wide, advance 0.8, so the block is 1.4 wide and 1 high.
        let left = text_strokes("AB", 1.0, [10.0, 5.0], Anchor::Left);
        let first = left[0][0];
        assert!((first[0] - 10.0).abs() < 1e-9 && (first[1] - 5.0).abs() < 1e-9);
        let b_first = left.iter().flatten().map(|p| p[0]).fold(f64::MIN, f64::max);
        assert!((b_first - (10.0 + 0.8 + 0.6)).abs() < 1e-9);
        let centred = text_strokes("AB", 1.0, [10.0, 5.0], Anchor::Center);
        let xs: Vec<f64> = centred.iter().flatten().map(|p| p[0]).collect();
        let ys: Vec<f64> = centred.iter().flatten().map(|p| p[1]).collect();
        let (minx, maxx) = (xs.iter().cloned().fold(f64::MAX, f64::min), xs.iter().cloned().fold(f64::MIN, f64::max));
        let (miny, maxy) = (ys.iter().cloned().fold(f64::MAX, f64::min), ys.iter().cloned().fold(f64::MIN, f64::max));
        assert!((((minx + maxx) / 2.0) - 10.0).abs() < 1e-9, "x centre {}", (minx + maxx) / 2.0);
        assert!((((miny + maxy) / 2.0) - 5.0).abs() < 1e-9, "y centre {}", (miny + maxy) / 2.0);
    }

    #[test]
    fn space_only_advances() {
        let s = text_strokes("A A", 1.0, [0.0, 0.0], Anchor::Left);
        // "A" has two polylines, so polyline 2 is the first stroke of the second A: two advances (1.6 mm) in
        assert_eq!(s.len(), 4);
        assert!((s[2][0][0] - 1.6).abs() < 1e-9);
        assert!(text_strokes("", 1.0, [0.0, 0.0], Anchor::Center).is_empty());
    }
}
