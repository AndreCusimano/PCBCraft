//! Minimal PDF 1.4 writer for vector pages: lines, polygons, circles (Bezier), text in the
//! standard Helvetica font. No external crate, no compression.

use super::plot::font;
use super::plot::{Page, Prim, Rgb};

/// Points per millimetre.
const PT_PER_MM: f64 = 72.0 / 25.4;
/// Bezier constant for a quarter circle.
const KAPPA: f64 = 0.552_284_749_8;

/// Writes the pages as one PDF document. An empty list gives one blank A4 page.
pub fn write(pages: &[Page], title: &str) -> Vec<u8> {
    let blank = [Page {
        size: [297.0, 210.0],
        prims: vec![],
    }];
    let pages: &[Page] = if pages.is_empty() { &blank } else { pages };
    let n = pages.len();
    // Object numbers: 1 catalog, 2 page tree, 3 font, 4 info, then a page and its content per page, then one
    // image object per picture (JPEG) in page order.
    let mut next = 5 + 2 * n;
    let mut images: Vec<Vec<(usize, Vec<u8>)>> = Vec::with_capacity(n);
    for page in pages {
        let mut page_images = vec![];
        for prim in &page.prims {
            if let Prim::Image { jpeg, px, .. } = prim {
                let mut body = format!(
                    "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                    px[0],
                    px[1],
                    jpeg.len()
                )
                .into_bytes();
                body.extend_from_slice(jpeg);
                body.extend_from_slice(b"\nendstream");
                page_images.push((next, body));
                next += 1;
            }
        }
        images.push(page_images);
    }
    let total = next - 1;
    let mut objs: Vec<Vec<u8>> = vec![Vec::new(); total + 1];
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 5 + 2 * i)).collect();
    objs[1] = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();
    objs[2] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), n).into_bytes();
    objs[3] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec();
    objs[4] = format!("<< /Title {} /Producer (PCBCraft) >>", utf16_hex(title)).into_bytes();
    for (i, page) in pages.iter().enumerate() {
        let (pw, ph) = (page.size[0] * PT_PER_MM, page.size[1] * PT_PER_MM);
        let content = content_stream(page, &images[i]);
        let xobjects: String = images[i].iter().map(|(num, _)| format!(" /Im{num} {num} 0 R")).collect();
        let xobject = if xobjects.is_empty() {
            String::new()
        } else {
            format!(" /XObject <<{xobjects} >>")
        };
        objs[5 + 2 * i] = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >>{xobject} /ProcSet [/PDF /Text ImageC] >> >>",
            6 + 2 * i
        )
        .into_bytes();
        for (num, body) in &images[i] {
            objs[*num] = body.clone();
        }
        let mut body = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        body.extend_from_slice(&content);
        body.extend_from_slice(b"\nendstream");
        objs[6 + 2 * i] = body;
    }

    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = vec![0usize; total + 1];
    for (num, body) in objs.iter().enumerate().skip(1) {
        offsets[num] = out.len();
        out.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", total + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{}\n%%EOF\n", total + 1, xref).as_bytes());
    out
}

/// A PDF text string in UTF-16BE with a byte order mark, as hex.
fn utf16_hex(s: &str) -> String {
    let mut out = String::from("<FEFF");
    for u in s.encode_utf16() {
        out.push_str(&format!("{u:04X}"));
    }
    out.push('>');
    out
}

fn rgb(c: Rgb) -> String {
    format!("{:.3} {:.3} {:.3}", c[0] as f64 / 255.0, c[1] as f64 / 255.0, c[2] as f64 / 255.0)
}

/// Converts a page point (mm, y down) to PDF points (y up).
struct Map {
    h: f64,
}

impl Map {
    fn p(&self, v: [f64; 2]) -> (f64, f64) {
        (v[0] * PT_PER_MM, self.h - v[1] * PT_PER_MM)
    }

    fn pt(&self, v: [f64; 2]) -> String {
        let (x, y) = self.p(v);
        format!("{x:.3} {y:.3}")
    }
}

fn path_of(m: &Map, pts: &[[f64; 2]]) -> String {
    let mut s = String::new();
    for (i, p) in pts.iter().enumerate() {
        s.push_str(&format!("{} {}\n", m.pt(*p), if i == 0 { "m" } else { "l" }));
    }
    s
}

/// A circle as four cubic Bezier arcs, in PDF points.
fn circle_path(m: &Map, c: [f64; 2], r: f64) -> String {
    let (cx, cy) = m.p(c);
    let r = r * PT_PER_MM;
    let k = KAPPA * r;
    format!(
        "{:.3} {:.3} m\n\
         {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n\
         {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n\
         {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n\
         {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n\
         h\n",
        cx + r,
        cy,
        cx + r,
        cy + k,
        cx + k,
        cy + r,
        cx,
        cy + r,
        cx - k,
        cy + r,
        cx - r,
        cy + k,
        cx - r,
        cy,
        cx - r,
        cy - k,
        cx - k,
        cy - r,
        cx,
        cy - r,
        cx + k,
        cy - r,
        cx + r,
        cy - k,
        cx + r,
        cy,
    )
}

/// PDF string literal of the WinAnsi bytes of `s`.
fn literal(s: &str) -> String {
    let mut out = String::from("(");
    for c in s.chars() {
        let b = font::winansi_byte(c);
        match b {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(b as char);
            }
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push(')');
    out
}

fn content_stream(page: &Page, images: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let m = Map { h: page.size[1] * PT_PER_MM };
    let mut s = String::from("1 J 1 j\n");
    let mut picture = 0;
    for p in &page.prims {
        match p {
            Prim::Image { at, size, .. } => {
                // The image's unit square is mapped onto the box: bottom-left corner, then width and height.
                let (x, y) = m.p([at[0], at[1] + size[1]]);
                let (w, h) = (size[0] * PT_PER_MM, size[1] * PT_PER_MM);
                if let Some((num, _)) = images.get(picture) {
                    s.push_str(&format!("q {w:.3} 0 0 {h:.3} {x:.3} {y:.3} cm /Im{num} Do Q\n"));
                }
                picture += 1;
            }
            Prim::Line { a, b, width, color } => {
                s.push_str(&format!("{} RG {:.3} w\n", rgb(*color), (width * PT_PER_MM).max(0.05)));
                s.push_str(&format!("{} m {} l S\n", m.pt(*a), m.pt(*b)));
            }
            Prim::Polyline { pts, width, color, closed } => {
                if pts.len() < 2 {
                    continue;
                }
                s.push_str(&format!("{} RG {:.3} w\n", rgb(*color), (width * PT_PER_MM).max(0.05)));
                s.push_str(&path_of(&m, pts));
                s.push_str(if *closed { "h S\n" } else { "S\n" });
            }
            Prim::Polygon { pts, color } => {
                if pts.len() < 3 {
                    continue;
                }
                s.push_str(&format!("{} rg\n", rgb(*color)));
                s.push_str(&path_of(&m, pts));
                s.push_str("h f\n");
            }
            Prim::Compound { rings, color } => {
                s.push_str(&format!("{} rg\n", rgb(*color)));
                for ring in rings.iter().filter(|r| r.len() >= 3) {
                    s.push_str(&path_of(&m, ring));
                    s.push_str("h\n");
                }
                s.push_str("f*\n");
            }
            Prim::Circle { c, r, width, color, filled } => {
                if *filled {
                    s.push_str(&format!("{} rg\n", rgb(*color)));
                    s.push_str(&circle_path(&m, *c, *r));
                    s.push_str("f\n");
                } else {
                    s.push_str(&format!("{} RG {:.3} w\n", rgb(*color), (width * PT_PER_MM).max(0.05)));
                    s.push_str(&circle_path(&m, *c, *r));
                    s.push_str("S\n");
                }
            }
            Prim::Text {
                pos,
                text,
                size,
                color,
                anchor,
                rot,
            } => {
                if text.is_empty() {
                    continue;
                }
                // Unit direction of the text in page space; the start moves back by the anchor share.
                let (sin, cos) = rot.to_radians().sin_cos();
                let width_mm = font::width_em(text) * size;
                let share = match anchor {
                    0 => 0.0,
                    1 => 0.5,
                    _ => 1.0,
                };
                let start = [pos[0] - cos * width_mm * share, pos[1] - sin * width_mm * share];
                let (x, y) = m.p(start);
                // Text matrix: x axis = (cos, -sin) and glyph up = (sin, cos) in PDF space.
                let (a, b, c, d) = (cos, -sin, sin, cos);
                s.push_str(&format!("{} rg\n", rgb(*color)));
                s.push_str(&format!(
                    "BT /F1 {:.3} Tf {:.5} {:.5} {:.5} {:.5} {:.3} {:.3} Tm {} Tj ET\n",
                    size * PT_PER_MM,
                    a,
                    b,
                    c,
                    d,
                    x,
                    y,
                    literal(text)
                ));
            }
        }
    }
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, demo_workspace, DocKind};
    use crate::output::plot::{default_layers, plot_board, plot_sheet};

    /// Byte offset of every "<n> 0 obj" in the file, checked against the xref table.
    fn check_xref(pdf: &[u8]) -> usize {
        // Offsets are byte offsets, so the search runs on the raw bytes (the header is not UTF-8).
        let sx = pdf.windows(9).rposition(|w| w == b"startxref").expect("startxref");
        let tail = std::str::from_utf8(&pdf[sx + 9..]).unwrap();
        let xref_at: usize = tail.split_whitespace().next().unwrap().parse().unwrap();
        assert_eq!(&pdf[xref_at..xref_at + 4], b"xref");
        let table = std::str::from_utf8(&pdf[xref_at..]).unwrap();
        let mut lines = table.lines();
        lines.next(); // "xref"
        let header: Vec<usize> = lines.next().unwrap().split(' ').map(|x| x.parse().unwrap()).collect();
        assert_eq!(header[0], 0);
        let count = header[1];
        let mut objects = 0;
        lines.next(); // the free entry for object 0
        for num in 1..count {
            let entry = lines.next().unwrap();
            assert!(entry.ends_with(" n ") || entry.ends_with(" n"), "in use: {entry}");
            let off: usize = entry[..10].parse().unwrap();
            let want = format!("{num} 0 obj");
            assert_eq!(&pdf[off..off + want.len()], want.as_bytes(), "object {num} at {off}");
            objects += 1;
        }
        assert_eq!(lines.next(), Some("trailer"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        objects
    }

    fn page_count(pdf: &[u8]) -> usize {
        let text = String::from_utf8_lossy(pdf);
        let i = text.find("/Count ").unwrap();
        text[i + 7..].split(' ').next().unwrap().parse().unwrap()
    }

    #[test]
    fn empty_document_is_still_valid() {
        let pdf = write(&[], "Empty");
        assert_eq!(page_count(&pdf), 1);
        check_xref(&pdf);
    }

    #[test]
    fn a4_landscape_mediabox_in_points() {
        let page = plot_sheet(&crate::model::Sheet::default(), "A");
        let pdf = write(&[page], "A4");
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 841.89 595.28]"), "{text}");
    }

    #[test]
    fn xref_offsets_point_at_their_objects() {
        let ws = demo_workspace();
        let DocKind::Sheet(s) = &ws.projects[1].docs[0].kind else {
            panic!("schematic")
        };
        let pages = vec![plot_sheet(s, "DemoBoard"), plot_sheet(s, "Second")];
        let pdf = write(&pages, "Demo (test)");
        assert_eq!(page_count(&pdf), 2);
        let objects = check_xref(&pdf);
        assert_eq!(objects, 4 + 2 * 2);
    }

    #[test]
    fn board_page_writes_and_title_is_utf16() {
        let pcb = demo_pcb();
        let page = plot_board(&pcb, &default_layers(&pcb), true);
        let pdf = write(&[page], "Board");
        check_xref(&pdf);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Title <FEFF0042006F006100720064>"), "title hex");
        assert!(text.contains("/Producer (PCBCraft)"));
    }

    #[test]
    fn text_is_escaped_for_the_string_literal() {
        assert_eq!(literal("a(b)c\\d"), "(a\\(b\\)c\\\\d)");
        assert_eq!(literal("\u{e9}"), "(\\351)");
    }

    #[test]
    fn circles_are_four_curves() {
        let m = Map { h: 100.0 };
        let p = circle_path(&m, [10.0, 10.0], 2.0);
        assert_eq!(p.matches(" c\n").count(), 4);
        assert!(p.ends_with("h\n"));
    }
}
