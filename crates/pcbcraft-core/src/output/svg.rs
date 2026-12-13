//! SVG writer for one vector page. The document is in millimetres (width and height in mm,
//! viewBox in mm), so line widths and font sizes read as printed.

use super::plot::font;
use super::plot::{Page, Prim, Rgb};

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn n(v: f64) -> String {
    format!("{v:.3}")
}

fn points(pts: &[[f64; 2]]) -> String {
    pts.iter().map(|p| format!("{},{}", n(p[0]), n(p[1]))).collect::<Vec<_>>().join(" ")
}

/// Escapes text for an XML element or attribute.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Writes one page as an SVG document.
pub fn write(page: &Page) -> String {
    let [w, h] = page.size;
    let mut s = String::new();
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}mm\" height=\"{}mm\" viewBox=\"0 0 {} {}\">\n",
        n(w),
        n(h),
        n(w),
        n(h)
    ));
    s.push_str(&format!("<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"#ffffff\"/>\n", n(w), n(h)));
    for p in &page.prims {
        match p {
            Prim::Line { a, b, width, color } => {
                s.push_str(&format!(
                    "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\"/>\n",
                    n(a[0]),
                    n(a[1]),
                    n(b[0]),
                    n(b[1]),
                    hex(*color),
                    n(*width)
                ));
            }
            Prim::Polyline { pts, width, color, closed } => {
                if pts.len() < 2 {
                    continue;
                }
                let tag = if *closed { "polygon" } else { "polyline" };
                s.push_str(&format!(
                    "<{tag} points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n",
                    points(pts),
                    hex(*color),
                    n(*width)
                ));
            }
            Prim::Polygon { pts, color } => {
                if pts.len() < 3 {
                    continue;
                }
                s.push_str(&format!("<polygon points=\"{}\" fill=\"{}\" stroke=\"none\"/>\n", points(pts), hex(*color)));
            }
            Prim::Compound { rings, color } => {
                let mut d = String::new();
                for ring in rings.iter().filter(|r| r.len() >= 3) {
                    for (i, q) in ring.iter().enumerate() {
                        d.push_str(&format!("{}{} {} ", if i == 0 { "M" } else { "L" }, n(q[0]), n(q[1])));
                    }
                    d.push_str("Z ");
                }
                if !d.is_empty() {
                    s.push_str(&format!(
                        "<path d=\"{}\" fill=\"{}\" fill-rule=\"evenodd\" stroke=\"none\"/>\n",
                        d.trim_end(),
                        hex(*color)
                    ));
                }
            }
            Prim::Circle { c, r, width, color, filled } => {
                if *filled {
                    s.push_str(&format!(
                        "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\"/>\n",
                        n(c[0]),
                        n(c[1]),
                        n(*r),
                        hex(*color)
                    ));
                } else {
                    s.push_str(&format!(
                        "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\"/>\n",
                        n(c[0]),
                        n(c[1]),
                        n(*r),
                        hex(*color),
                        n(*width)
                    ));
                }
            }
            Prim::Image { at, size, jpeg, .. } => {
                // The picture is embedded in the file, so the SVG stands alone.
                let href = format!("data:image/jpeg;base64,{}", crate::model::base64_encode(jpeg));
                s.push_str(&format!(
                    "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" href=\"{}\"/>\n",
                    n(at[0]),
                    n(at[1]),
                    n(size[0]),
                    n(size[1]),
                    href
                ));
            }
            Prim::Text {
                pos,
                text,
                size,
                color,
                anchor,
                rot,
            } => {
                let anchor_name = match anchor {
                    0 => "start",
                    1 => "middle",
                    _ => "end",
                };
                let turn = if *rot != 0.0 {
                    format!(" transform=\"rotate({} {} {})\"", n(*rot), n(pos[0]), n(pos[1]))
                } else {
                    String::new()
                };
                s.push_str(&format!(
                    "<text x=\"{}\" y=\"{}\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"{}\" fill=\"{}\" text-anchor=\"{}\"{}>{}</text>\n",
                    n(pos[0]),
                    n(pos[1]),
                    n(*size),
                    hex(*color),
                    anchor_name,
                    turn,
                    esc(text)
                ));
            }
        }
    }
    s.push_str("</svg>\n");
    s
}

/// Width of a string in mm, for callers that lay out text beside the drawing.
pub fn text_width_mm(text: &str, size_mm: f64) -> f64 {
    font::width_em(text) * size_mm
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, demo_workspace, DocKind, Sheet};
    use crate::output::plot::{default_layers, plot_board, plot_sheet};

    /// Checks that the tags nest properly: every element that is opened is closed in order.
    fn assert_well_formed(doc: &str) {
        let mut stack: Vec<String> = vec![];
        let mut rest = doc;
        while let Some(i) = rest.find('<') {
            let end = rest[i..].find('>').expect("tag is closed") + i;
            let tag = &rest[i + 1..end];
            rest = &rest[end + 1..];
            if tag.starts_with('?') || tag.starts_with('!') || tag.ends_with('/') {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                assert_eq!(stack.pop().as_deref(), Some(name.trim()), "closing tag </{name}> matches");
            } else {
                let name = tag.split_whitespace().next().unwrap().to_string();
                stack.push(name);
            }
        }
        assert!(stack.is_empty(), "unclosed: {stack:?}");
    }

    #[test]
    fn a4_sheet_is_well_formed_with_mm_size() {
        let svg = write(&plot_sheet(&Sheet::default(), "Blank"));
        assert_well_formed(&svg);
        assert!(
            svg.contains("width=\"297.000mm\" height=\"210.000mm\" viewBox=\"0 0 297.000 210.000\""),
            "{}",
            &svg[..200]
        );
    }

    #[test]
    fn demo_sheet_and_board_are_well_formed() {
        let ws = demo_workspace();
        let DocKind::Sheet(s) = &ws.projects[1].docs[0].kind else {
            panic!("schematic")
        };
        assert_well_formed(&write(&plot_sheet(s, "DemoBoard")));
        let pcb = demo_pcb();
        let svg = write(&plot_board(&pcb, &default_layers(&pcb), false));
        assert_well_formed(&svg);
        assert!(svg.contains("DemoBoard v1.0"));
    }

    #[test]
    fn text_is_escaped() {
        assert_eq!(esc("a<b & \"c\""), "a&lt;b &amp; &quot;c&quot;");
    }
}
