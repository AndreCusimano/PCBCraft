//! KiCad worksheet reader (`.kicad_wks`): a page layout with its title block, converted to a PCBCraft
//! `SheetTemplate`. Clean-room: written from the public file-format description, read with the S-expression
//! reader of `interop::sexpr`.
//!
//! Coordinates: an element gives its corner (`ltcorner`, `rtcorner`, `lbcorner`, `rbcorner`; default
//! bottom-right) and offsets in mm from that corner, positive into the page. That is the convention of
//! `SheetTemplate` with its origin at the corner, so the title block is the bottom-right elements, with its
//! origin at the corner of its largest rectangle. Elements on the other corners are the page frame: the
//! zone ticks and numbers become the `Zones` frame (its zone counts from the tick spacing), anything else
//! there is skipped with a warning.
//!
//! Texts: KiCad variables (`${TITLE}`, `${COMMENT1}`, `${#}`, ...) and the old `%T`, `%R`, `%C0` codes become
//! PCBCraft parameters (`[Title]`, `[Comment1]`, `[SheetNumber]`, ...); see `var_text` and `legacy_text`.
//! Repeated elements (`repeat`, `incrx`, `incry`) are expanded inside the block. Embedded bitmaps become
//! pictures of the block (their size: pixels / 300 dpi x scale, the KiCad default resolution).

use super::MM_PER_SCH_UNIT;
use crate::interop::sexpr::{self, Sx};
use crate::model::{base64_decode, base64_encode, paper_mm, FrameStyle, SheetTemplate, TbAlign, TbAnchor, TbImage, TbLine, TbRect, TbText, TbVAlign};
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use std::collections::BTreeSet;
use std::path::Path;

/// mm per sheet unit (10 mil).
const MM: f64 = MM_PER_SCH_UNIT;
/// KiCad's default resolution of an embedded bitmap (its scale is relative to it), dots per inch.
const BITMAP_DPI: f64 = 300.0;
/// Elements within this distance (mm) of a page edge are in the frame strip.
const STRIP_MM: f64 = 3.0;
/// KiCad's defaults when the worksheet has no setup: text size and margin (mm).
const DEFAULT_TEXT_MM: f64 = 1.5;
const DEFAULT_MARGIN_MM: f64 = 10.0;
/// Parameters the block fills in itself (`project::params`); the others are sheet or template parameters.
const SPECIAL: [&str; 10] = [
    "Title",
    "DocumentName",
    "SheetNumber",
    "SheetTotal",
    "Date",
    "CurrentDate",
    "CurrentTime",
    "ProjectName",
    "Version",
    "Variant",
];

/// What the import made of a worksheet, with the messages of what was left out.
#[derive(Clone, Debug)]
pub struct WksImport {
    pub template: SheetTemplate,
    /// One line per element or variable that was skipped or changed (deduplicated).
    pub warnings: Vec<String>,
    /// Frame elements (zone ticks, zone numbers, frame lines) that the Zones frame draws instead.
    pub frame_items: usize,
    /// Zone columns and rows of the frame (both 1 when the page has no zones).
    pub zones: [u32; 2],
    /// Size of the block in mm.
    pub block_mm: [f64; 2],
}

impl WksImport {
    /// One line for the report: counts of the block's elements.
    pub fn summary(&self) -> String {
        let t = &self.template;
        format!(
            "{} lines, {} rectangles, {} texts, {} pictures; frame {} ({} x {} zones, {} frame items); block {:.2} x {:.2} mm; {} warning(s)",
            t.lines.len(),
            t.rects.len(),
            t.texts.len(),
            t.images.len(),
            t.frame_style().label(),
            self.zones[0],
            self.zones[1],
            self.frame_items,
            self.block_mm[0],
            self.block_mm[1],
            self.warnings.len()
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Corner {
    Lt,
    Rt,
    Lb,
    Rb,
}

/// A point: offsets in mm from its corner.
#[derive(Clone, Copy, Debug)]
struct P {
    x: f64,
    y: f64,
    c: Corner,
}

/// `(repeat n) (incrx dx) (incry dy)`: copies `k` of the element are moved by `k * incr`.
#[derive(Clone, Copy, Debug)]
struct Rep {
    n: u32,
    incx: f64,
    incy: f64,
}

#[derive(Debug)]
enum Item {
    Line {
        a: P,
        b: P,
        rep: Rep,
    },
    Rect {
        a: P,
        b: P,
        rep: Rep,
    },
    Text {
        text: String,
        pos: P,
        size: f64,
        bold: bool,
        italic: bool,
        align: TbAlign,
        valign: TbVAlign,
        rep: Rep,
    },
    Image {
        pos: P,
        scale: f64,
        bytes: Vec<u8>,
        rep: Rep,
    },
    Poly {
        pts: Vec<P>,
        rep: Rep,
    },
}

impl Item {
    fn corner(&self) -> Corner {
        match self {
            Item::Line { a, .. } | Item::Rect { a, .. } => a.c,
            Item::Text { pos, .. } | Item::Image { pos, .. } => pos.c,
            Item::Poly { pts, .. } => pts.first().map_or(Corner::Rb, |p| p.c),
        }
    }
}

/// A corner word of the format; a missing or unknown word is the bottom-right corner (KiCad's default).
fn corner(word: Option<&str>) -> Corner {
    match word {
        Some("ltcorner") => Corner::Lt,
        Some("rtcorner") => Corner::Rt,
        Some("lbcorner") => Corner::Lb,
        _ => Corner::Rb,
    }
}

fn corner_name(c: Corner) -> &'static str {
    match c {
        Corner::Lt => "top-left",
        Corner::Rt => "top-right",
        Corner::Lb => "bottom-left",
        Corner::Rb => "bottom-right",
    }
}

/// `(head x y [corner])` child of `c` as a point.
fn point(c: &Sx, head: &str) -> Option<P> {
    let p = c.child(head)?;
    Some(P {
        x: p.arg_num(0)?,
        y: p.arg_num(1)?,
        c: corner(p.arg(2)),
    })
}

fn rep_of(c: &Sx) -> Rep {
    Rep {
        n: c.value_num("repeat").map_or(1, |n| n.max(1.0) as u32),
        incx: c.value_num("incrx").unwrap_or(0.0),
        incy: c.value_num("incry").unwrap_or(0.0),
    }
}

/// The bytes of an embedded bitmap: hex (a PNG as "89504e47...") or base64.
fn decode_data(s: &str) -> Option<Vec<u8>> {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let hex = t.len() >= 8 && t.len().is_multiple_of(2) && t.chars().all(|c| c.is_ascii_hexdigit()) && t[..8].eq_ignore_ascii_case("89504e47");
    if hex {
        (0..t.len()).step_by(2).map(|i| u8::from_str_radix(&t[i..i + 2], 16).ok()).collect()
    } else {
        base64_decode(&t)
    }
}

/// Reads one element of the worksheet; None when it is malformed.
fn read_item(c: &Sx, head: &str, text_mm: f64) -> Option<Item> {
    match head {
        "line" | "rect" => {
            let a = point(c, "start")?;
            let mut b = point(c, "end")?;
            b.c = a.c;
            let rep = rep_of(c);
            Some(if head == "line" { Item::Line { a, b, rep } } else { Item::Rect { a, b, rep } })
        }
        "tbtext" => {
            let pos = point(c, "pos")?;
            let font = c.child("font");
            let size = font.and_then(|f| f.child("size")).and_then(|s| s.arg_num(0));
            let mut align = TbAlign::Left;
            // Default vertical position: the bottom of the text on the point (KiCad's baseline).
            let mut valign = TbVAlign::Bottom;
            for w in c.child("justify").map(|j| j.args()).unwrap_or(&[]).iter().filter_map(|a| a.text()) {
                match w {
                    "left" => align = TbAlign::Left,
                    "center" => align = TbAlign::Center,
                    "right" => align = TbAlign::Right,
                    "top" => valign = TbVAlign::Top,
                    "middle" => valign = TbVAlign::Middle,
                    "bottom" => valign = TbVAlign::Bottom,
                    _ => {}
                }
            }
            Some(Item::Text {
                text: c.arg(0).unwrap_or("").to_string(),
                pos,
                size: size.unwrap_or(text_mm),
                bold: font.is_some_and(|f| f.has_flag("bold")),
                italic: font.is_some_and(|f| f.has_flag("italic")),
                align,
                valign,
                rep: rep_of(c),
            })
        }
        "bitmap" => {
            let pos = point(c, "pos")?;
            let text: String = c.child("data")?.args().iter().filter_map(|a| a.text()).collect();
            Some(Item::Image {
                pos,
                scale: c.value_num("scale").unwrap_or(1.0),
                bytes: decode_data(&text)?,
                rep: rep_of(c),
            })
        }
        "polygon" => {
            let base = point(c, "pos").unwrap_or(P { x: 0.0, y: 0.0, c: Corner::Rb });
            let pts: Vec<P> = c
                .child("pts")?
                .children("xy")
                .filter_map(|xy| {
                    Some(P {
                        x: base.x + xy.arg_num(0)?,
                        y: base.y + xy.arg_num(1)?,
                        c: base.c,
                    })
                })
                .collect();
            (pts.len() >= 2).then_some(Item::Poly { pts, rep: rep_of(c) })
        }
        _ => None,
    }
}

/// The size in pixels of a picture (any format the image crate reads).
fn pixel_size(bytes: &[u8]) -> Option<[u32; 2]> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    Some([w, h])
}

fn note(warn: &mut Vec<String>, msg: String) {
    if !warn.contains(&msg) {
        warn.push(msg);
    }
}

/// The PCBCraft text of a KiCad `${NAME}` variable; None when there is no equivalent.
fn var_text(name: &str, paper: &str) -> Option<String> {
    let p = |n: &str| format!("[{n}]");
    Some(match name {
        "TITLE" => p("Title"),
        "REVISION" => p("Revision"),
        "ISSUE_DATE" => p("Date"),
        "COMPANY" => p("CompanyName"),
        "#" => p("SheetNumber"),
        "##" => p("SheetTotal"),
        "SHEETNAME" | "FILENAME" => p("DocumentName"),
        "PAPER" => paper.to_string(),
        _ => {
            let d: usize = name.strip_prefix("COMMENT")?.parse().ok()?;
            if !(1..=9).contains(&d) {
                return None;
            }
            p(&format!("Comment{d}"))
        }
    })
}

/// The PCBCraft text of an old-style `%X` code (`%C` and `%Cn` are handled by the caller).
fn legacy_text(code: char, paper: &str) -> Option<String> {
    let p = |n: &str| format!("[{n}]");
    Some(match code {
        'T' => p("Title"),
        'R' => p("Revision"),
        'D' => p("Date"),
        'S' => p("SheetNumber"),
        'N' => p("SheetTotal"),
        'F' => p("DocumentName"),
        'Z' => paper.to_string(),
        _ => return None,
    })
}

/// The text with its KiCad variables replaced. Names with no equivalent are left empty and reported once.
fn expand(raw: &str, paper: &str, warn: &mut Vec<String>) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' && chars.get(i + 1) == Some(&'{') {
            if let Some(end) = chars[i + 2..].iter().position(|&c| c == '}') {
                let name: String = chars[i + 2..i + 2 + end].iter().collect();
                match var_text(name.trim(), paper) {
                    Some(t) => out.push_str(&t),
                    None => note(warn, format!("KiCad variable ${{{}}} has no PCBCraft equivalent: left empty", name.trim())),
                }
                i += end + 3;
                continue;
            }
        }
        if chars[i] == '%' && i + 1 < chars.len() {
            let c = chars[i + 1];
            if c == '%' {
                out.push('%');
                i += 2;
                continue;
            }
            if c == 'C' {
                // %C0 and %C alone are the company, %C1..%C9 the comments.
                let (digit, adv) = match chars.get(i + 2).and_then(|d| d.to_digit(10)) {
                    Some(d) => (d, 3),
                    None => (0, 2),
                };
                out.push_str(&if digit == 0 {
                    "[CompanyName]".to_string()
                } else {
                    format!("[Comment{digit}]")
                });
                i += adv;
                continue;
            }
            if let Some(t) = legacy_text(c, paper) {
                out.push_str(&t);
                i += 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// The parameter names (`[Name]`) of a text that are not special: the template's own parameters.
fn param_names(text: &str) -> Vec<String> {
    let mut names = vec![];
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']') else {
            break;
        };
        let name = &rest[open + 1..open + close];
        if !name.is_empty() && !SPECIAL.contains(&name) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            names.push(name.to_string());
        }
        rest = &rest[open + close + 1..];
    }
    names
}

/// Reads a worksheet and converts it. `paper` is the paper the template is made for ("A4", "A3", ...): it
/// sets the zone counts (the tick spacing over the paper size) and the text of `${PAPER}`.
pub fn import(text: &str, paper: &str) -> Result<WksImport, String> {
    let root = sexpr::parse(text)?;
    if root.head() != Some("kicad_wks") {
        return Err("not a KiCad worksheet: the file has no (kicad_wks ...) list".into());
    }
    let mut warn: Vec<String> = vec![];
    let mut text_mm = DEFAULT_TEXT_MM;
    let mut margin_mm = DEFAULT_MARGIN_MM;
    if let Some(s) = root.child("setup") {
        text_mm = s.child("textsize").and_then(|t| t.arg_num(0)).unwrap_or(text_mm);
        let margins: Vec<f64> = ["left_margin", "right_margin", "top_margin", "bottom_margin"]
            .iter()
            .filter_map(|k| s.value_num(k))
            .collect();
        if !margins.is_empty() {
            margin_mm = margins.iter().cloned().fold(0.0, f64::max);
        }
    }

    let mut items: Vec<Item> = vec![];
    for c in root.args() {
        let Some(head) = c.head() else { continue };
        // The setup and the file's own version and generator carry nothing of the block.
        if matches!(head, "setup" | "version" | "generator" | "generator_version") {
            continue;
        }
        match read_item(c, head, text_mm) {
            Some(it) => items.push(it),
            None if matches!(head, "line" | "rect" | "tbtext" | "bitmap" | "polygon") => {
                note(&mut warn, format!("a '{head}' element could not be read: skipped"))
            }
            None => note(&mut warn, format!("element '{head}' has no PCBCraft equivalent: skipped")),
        }
    }

    // The block: the largest rectangle from the bottom-right corner, else the box of the bottom-right elements.
    let mut block: Option<[f64; 4]> = None;
    for it in &items {
        if let Item::Rect { a, b, .. } = it {
            if a.c == Corner::Rb {
                let r = [a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)];
                let area = (r[2] - r[0]) * (r[3] - r[1]);
                if area > 1.0 && block.is_none_or(|o| area > (o[2] - o[0]) * (o[3] - o[1])) {
                    block = Some(r);
                }
            }
        }
    }
    if block.is_none() {
        let mut pts: Vec<(f64, f64)> = vec![];
        for it in items.iter().filter(|i| i.corner() == Corner::Rb) {
            match it {
                Item::Line { a, b, .. } | Item::Rect { a, b, .. } => pts.extend([(a.x, a.y), (b.x, b.y)]),
                Item::Text { pos, .. } | Item::Image { pos, .. } => pts.push((pos.x, pos.y)),
                Item::Poly { pts: p, .. } => pts.extend(p.iter().map(|q| (q.x, q.y))),
            }
        }
        if pts.is_empty() {
            return Err("the worksheet has no element on the bottom-right corner: there is no title block to convert".into());
        }
        let xs = pts.iter().map(|p| p.0);
        let ys = pts.iter().map(|p| p.1);
        let r = [
            xs.clone().fold(f64::MAX, f64::min),
            ys.clone().fold(f64::MAX, f64::min),
            xs.fold(f64::MIN, f64::max),
            ys.fold(f64::MIN, f64::max),
        ];
        note(&mut warn, "no rectangle around the title block: its box is the box of its elements".into());
        block = Some(r);
    }
    let block = block.unwrap_or([0.0; 4]);
    let [minx, miny, maxx, maxy] = block;
    let inside = |x: f64, y: f64| x >= minx - 0.01 && x <= maxx + 0.01 && y >= miny - 0.01 && y <= maxy + 0.01;

    // The frame: zone ticks on the other corners. Their spacing gives the zone counts over the paper.
    let (pw, ph) = paper_mm(paper);
    let (mut tick_x, mut tick_y): (Option<f64>, Option<f64>) = (None, None);
    let mut frame_items = 0usize;
    let in_strip = |p: &P| p.x <= STRIP_MM || p.y <= STRIP_MM;
    for it in items.iter().filter(|i| i.corner() != Corner::Rb) {
        match it {
            Item::Line { a, b, rep } | Item::Rect { a, b, rep } if in_strip(a) && in_strip(b) => {
                frame_items += 1;
                if matches!(it, Item::Line { .. }) {
                    if (a.x - b.x).abs() < 1e-6 && rep.incx > 0.0 {
                        tick_x.get_or_insert(rep.incx);
                    }
                    if (a.y - b.y).abs() < 1e-6 && rep.incy > 0.0 {
                        tick_y.get_or_insert(rep.incy);
                    }
                }
            }
            Item::Text { text, pos, .. } if in_strip(pos) && text.trim().chars().count() <= 2 => frame_items += 1,
            _ => note(
                &mut warn,
                format!("an element on the {} corner is outside the frame strip: skipped", corner_name(it.corner())),
            ),
        }
    }
    let (style, zones) = if tick_x.is_none() && tick_y.is_none() {
        (FrameStyle::None, [1, 1])
    } else {
        let cols = tick_x.map_or(1, |t| (pw as f64 / t).ceil().max(1.0) as u32);
        let rows = tick_y.map_or(1, |t| (ph as f64 / t).ceil().max(1.0) as u32);
        (FrameStyle::Zones, [cols, rows])
    };

    // Block coordinates: mm from the block's bottom-right corner, in sheet units.
    let u = |mm: f64| (mm / MM) as f32;
    let tx = |x: f64| u(x - minx);
    let ty = |y: f64| u(y - miny);
    let mut params: BTreeSet<String> = BTreeSet::new();
    let mut lines: Vec<TbLine> = vec![];
    let mut rects: Vec<TbRect> = vec![];
    let mut texts: Vec<TbText> = vec![];
    let mut images: Vec<TbImage> = vec![];
    let mut copies_outside = 0usize;

    for it in items.iter().filter(|i| i.corner() == Corner::Rb) {
        let reps = match it {
            Item::Line { rep, .. } | Item::Rect { rep, .. } | Item::Text { rep, .. } | Item::Image { rep, .. } | Item::Poly { rep, .. } => *rep,
        };
        for k in 0..reps.n {
            let (dx, dy) = (k as f64 * reps.incx, k as f64 * reps.incy);
            match it {
                Item::Line { a, b, .. } | Item::Rect { a, b, .. } => {
                    let (pa, pb) = ((a.x + dx, a.y + dy), (b.x + dx, b.y + dy));
                    if !(inside(pa.0, pa.1) && inside(pb.0, pb.1)) {
                        copies_outside += 1;
                        continue;
                    }
                    if matches!(it, Item::Line { .. }) {
                        lines.push(TbLine {
                            a: [tx(pa.0), ty(pa.1)],
                            b: [tx(pb.0), ty(pb.1)],
                            width: 0.0,
                        });
                    } else {
                        rects.push(TbRect {
                            a: [tx(pa.0), ty(pa.1)],
                            b: [tx(pb.0), ty(pb.1)],
                            width: 0.0,
                        });
                    }
                }
                Item::Text {
                    text,
                    pos,
                    size,
                    bold,
                    italic,
                    align,
                    valign,
                    ..
                } => {
                    let (x, y) = (pos.x + dx, pos.y + dy);
                    if !inside(x, y) {
                        copies_outside += 1;
                        continue;
                    }
                    if *italic {
                        note(&mut warn, "italic text is drawn upright (the title block has no italic)".into());
                    }
                    let expanded = expand(text, paper, &mut warn);
                    let lines_of: Vec<&str> = expanded.split('\n').collect();
                    let size_u = u(*size);
                    let lh = size_u * 1.25;
                    let n = lines_of.len() as f32;
                    let (x0, y0) = (tx(x), ty(y));
                    for (i, line) in lines_of.iter().enumerate() {
                        let fi = i as f32;
                        // Lines of a multi-line text stack from the anchor: upwards when it sits at the bottom.
                        let yi = match valign {
                            TbVAlign::Bottom => y0 + (n - 1.0 - fi) * lh,
                            TbVAlign::Top => y0 - fi * lh,
                            TbVAlign::Middle => y0 + ((n - 1.0) / 2.0 - fi) * lh,
                        };
                        if line.trim().is_empty() {
                            continue;
                        }
                        for p in param_names(line) {
                            params.insert(p);
                        }
                        texts.push(TbText {
                            x: x0,
                            y: yi,
                            text: line.to_string(),
                            size: size_u,
                            bold: *bold,
                            align: *align,
                            valign: *valign,
                        });
                    }
                }
                Item::Image { pos, scale, bytes, .. } => {
                    let Some([pw_px, ph_px]) = pixel_size(bytes) else {
                        note(&mut warn, "a bitmap is not a PNG or JPEG picture: skipped".into());
                        continue;
                    };
                    // The anchor is the top-left corner of the picture; its size is pixels / 300 dpi x scale.
                    let w_mm = pw_px as f64 / BITMAP_DPI * 25.4 * scale;
                    let h_mm = ph_px as f64 / BITMAP_DPI * 25.4 * scale;
                    let (x, y) = (pos.x + dx, pos.y + dy);
                    if !inside(x, y) || !inside(x - w_mm, y - h_mm) {
                        copies_outside += 1;
                        continue;
                    }
                    let name = format!("bitmap{}.png", images.len() + 1);
                    images.push(TbImage {
                        x: u(x - w_mm - minx),
                        y: u(y - h_mm - miny),
                        w: u(w_mm),
                        h: u(h_mm),
                        keep_aspect: true,
                        px: [pw_px, ph_px],
                        name,
                        data: base64_encode(bytes),
                    });
                }
                Item::Poly { pts, .. } => {
                    let moved: Vec<(f64, f64)> = pts.iter().map(|p| (p.x + dx, p.y + dy)).collect();
                    if !moved.iter().all(|&(x, y)| inside(x, y)) {
                        copies_outside += 1;
                        continue;
                    }
                    for j in 0..moved.len() {
                        let (p, q) = (moved[j], moved[(j + 1) % moved.len()]);
                        lines.push(TbLine {
                            a: [tx(p.0), ty(p.1)],
                            b: [tx(q.0), ty(q.1)],
                            width: 0.0,
                        });
                    }
                }
            }
        }
    }
    if copies_outside > 0 {
        note(&mut warn, format!("{copies_outside} elements or copies fall outside the title block: skipped"));
    }

    let params: Vec<(String, String)> = params.into_iter().map(|p| (p, String::new())).collect();
    let tpl = SheetTemplate {
        paper: paper.to_string(),
        unit_mm: crate::model::DEFAULT_UNIT_MM,
        grid_origin: Default::default(),
        show_zones: style == FrameStyle::Zones,
        zones_h: zones[0],
        zones_v: zones[1],
        frame: Some(style),
        margin: Some(u(margin_mm)),
        sheet_corner: TbAnchor::BottomRight,
        origin: Some(TbAnchor::BottomRight),
        size: [u(maxx - minx), u(maxy - miny)],
        lines,
        texts,
        arcs: vec![],
        circles: vec![],
        curves: vec![],
        rects,
        images,
        params,
        ..SheetTemplate::default()
    };
    Ok(WksImport {
        template: tpl,
        warnings: warn,
        frame_items,
        zones,
        block_mm: [maxx - minx, maxy - miny],
    })
}

/// Reads a worksheet file (`import`). The paper is the template's paper.
pub fn import_file(path: &Path, paper: &str) -> Result<WksImport, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    import(&text, paper)
}

/// The default name of a template made from a file: its file name without the extension, underscores as spaces.
pub fn default_name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().replace('_', " "))
        .unwrap_or_else(|| "KiCad worksheet".into())
}

/// Adds `tpl` to the template store of the library folder `dir` as item `name`. A name that is taken (a
/// built-in or a user item) gets " (2)", " (3)", ... Returns the name it was saved under.
pub fn add_to_library(dir: &Path, name: &str, tpl: &SheetTemplate, description: &str) -> Result<String, String> {
    let base = name.trim();
    if base.is_empty() {
        return Err("A template needs a name".into());
    }
    let taken: Vec<String> = store::items(dir, StoreKind::Templates).into_iter().map(|i| i.name).collect();
    let mut final_name = base.to_string();
    let mut k = 2;
    while taken.contains(&final_name) {
        final_name = format!("{base} ({k})");
        k += 1;
    }
    let data = serde_json::to_value(tpl).map_err(|e| e.to_string())?;
    store::save_item(
        dir,
        StoreKind::Templates,
        StoreItem {
            folder: String::new(),
            name: final_name.clone(),
            description: description.to_string(),
            data,
        },
    )?;
    Ok(final_name)
}

/// `pcbcraft --kicad-wks-to-template <file.kicad_wks> --library-dir <folder> [--name NAME] [--paper A4]`:
/// converts the worksheet and adds it to the folder's `SheetTemplates.json`. Returns the exit code.
pub fn cli(args: &[String], i: usize) -> i32 {
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|j| args.get(j + 1)).cloned();
    let (Some(file), Some(dir)) = (args.get(i + 1).cloned(), flag("--library-dir")) else {
        eprintln!("usage: pcbcraft --kicad-wks-to-template <file.kicad_wks> --library-dir <folder> [--name NAME] [--paper A4]");
        return 2;
    };
    let path = Path::new(&file);
    let paper = flag("--paper").unwrap_or_else(|| "A4".into());
    let name = flag("--name").unwrap_or_else(|| default_name(path));
    let result = import_file(path, &paper).and_then(|r| {
        let description = format!(
            "Imported from the KiCad worksheet {}",
            path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
        );
        let saved = add_to_library(Path::new(&dir), &name, &r.template, &description)?;
        Ok((saved, r))
    });
    match result {
        Ok((saved, r)) => {
            for w in &r.warnings {
                eprintln!("warning: {w}");
            }
            println!(
                "template '{saved}' added to {}: {}",
                store::path(Path::new(&dir), StoreKind::Templates).display(),
                r.summary()
            );
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worksheet with a block rectangle, a line from each corner, a title text with variables and a
    /// repeated text with a `%R` code.
    const SMALL: &str = r#"(kicad_wks (version 20231118) (generator "t")
        (setup (textsize 1.5 1.5) (left_margin 10) (right_margin 10) (top_margin 10) (bottom_margin 10))
        (rect (name "") (start 103.6 35.02) (end 2 2) (comment "block"))
        (line (name "") (start 50 2 ltcorner) (end 50 0 ltcorner) (repeat 30) (incrx 50))
        (line (name "") (start 0 50 ltcorner) (end 2 50 ltcorner) (repeat 30) (incry 50))
        (line (name "") (start 50 2 lbcorner) (end 50 0 lbcorner) (repeat 30) (incrx 50))
        (line (name "") (start 0 50 rtcorner) (end 2 50 rtcorner) (repeat 30) (incry 50))
        (line (name "") (start 103.6 5.81) (end 2 5.81))
        (line (name "") (start 27.4 5.81) (end 27.4 2))
        (tbtext "Title: ${TITLE}" (name "") (pos 102.965 9.62) (font (size 4 4) bold italic))
        (tbtext "Order:\n${COMMENT5}" (name "") (pos 102.965 17.24) (font (size 2 2) bold) (justify center))
        (tbtext "Rev %R" (name "") (pos 52.165 3.905) (font (size 1.5 1.5)) (repeat 3) (incrx 10))
        (tbtext "1" (name "") (pos 25 1 ltcorner) (font (size 1.3 1.3)) (repeat 100) (incrx 50))
    )"#;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-wks-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn block_lines_and_rectangle_come_from_the_bottom_right() {
        let r = import(SMALL, "A4").expect("reads");
        let t = &r.template;
        assert_eq!(t.sheet_corner, TbAnchor::BottomRight);
        assert_eq!(t.origin(), TbAnchor::BottomRight);
        // The block is 101.6 x 33.02 mm: the rectangle from offset 2 to 103.6 and 2 to 35.02.
        assert!((r.block_mm[0] - 101.6).abs() < 1e-9 && (r.block_mm[1] - 33.02).abs() < 1e-9);
        assert!((t.size[0] - 400.0).abs() < 0.01 && (t.size[1] - 130.0).abs() < 0.01, "in units: {:?}", t.size);
        assert_eq!(t.rects.len(), 1, "the block rectangle is kept");
        // The horizontal line at offset y = 5.81 is 3.81 mm above the block's bottom: 15 units.
        let hl = t
            .lines
            .iter()
            .find(|l| (l.a[1] - 15.0).abs() < 0.05 && (l.b[1] - 15.0).abs() < 0.05)
            .expect("the line");
        assert!(
            (hl.a[0] - 400.0).abs() < 0.05 && (hl.b[0] - 0.0).abs() < 0.05,
            "from the right edge to the left edge"
        );
        assert!(t.lines.iter().all(|l| l.width == 0.0));
    }

    #[test]
    fn the_frame_is_zones_with_the_tick_counts_of_the_paper() {
        let r = import(SMALL, "A4").expect("reads");
        // A4 landscape: 297 mm / 50 mm = 6 columns, 210 mm / 50 mm = 5 rows.
        assert_eq!(r.zones, [6, 5]);
        assert_eq!(r.template.frame_style(), FrameStyle::Zones);
        assert_eq!((r.template.zones_h, r.template.zones_v), (6, 5));
        assert_eq!(r.template.margin, Some((10.0 / MM) as f32), "the setup margin");
        // The frame items (ticks and the corner number) are the frame's, not the block's.
        assert!(r.frame_items >= 5);
        assert!(r.template.texts.iter().all(|t| t.text != "1"), "the zone number is not in the block");
        assert!(
            r.warnings.iter().all(|w| !w.contains("corner")),
            "no warning for frame elements in the strip: {:?}",
            r.warnings
        );
        assert_eq!(r.warnings.len(), 1, "only the italic note: {:?}", r.warnings);
    }

    #[test]
    fn variables_become_parameters_and_repeats_are_expanded() {
        let r = import(SMALL, "A4").expect("reads");
        let t = &r.template;
        let title = t.texts.iter().find(|x| x.text == "Title: [Title]").expect("the title text");
        assert_eq!(title.size, (4.0 / MM) as f32);
        assert!(title.bold);
        // Anchor: offset (102.965, 9.62) from the bottom-right, relative to the block's corner at offset 2.
        assert!((title.x - ((102.965 - 2.0) / MM) as f32).abs() < 0.05);
        assert!((title.y - ((9.62 - 2.0) / MM) as f32).abs() < 0.05);
        assert_eq!(title.valign, TbVAlign::Bottom, "the default: the text sits on its point");
        // Two lines, centred: the value line is the lower one and the label sits one line above.
        let label = t.texts.iter().find(|x| x.text == "Order:").expect("label");
        let value = t.texts.iter().find(|x| x.text == "[Comment5]").expect("value");
        assert_eq!(label.align, TbAlign::Center);
        assert_eq!(value.align, TbAlign::Center);
        assert!(label.y > value.y && (label.y - value.y - 1.25 * label.size).abs() < 0.01);
        // The repeat: three copies, 10 mm apart.
        let revs: Vec<&TbText> = t.texts.iter().filter(|x| x.text == "Rev [Revision]").collect();
        assert_eq!(revs.len(), 3, "the repeated text is expanded");
        // incrx moves the copies toward the block's left edge, as KiCad's offsets do: x grows by 10 mm each.
        assert!(((revs[1].x - revs[0].x) - (10.0 / MM) as f32).abs() < 0.05);
        assert!(t.params.iter().any(|(n, _)| n == "Revision") && t.params.iter().any(|(n, _)| n == "Comment5"));
        assert!(!t.params.iter().any(|(n, _)| n == "Title"), "specials are not template parameters");
    }

    #[test]
    fn a_bitmap_becomes_a_picture_of_the_block() {
        // A 20 x 10 PNG, scale 0.5: 20 / 300 in x 25.4 x 0.5 = 0.847 mm wide.
        let mut buf = Vec::new();
        let img = image::RgbaImage::from_pixel(20, 10, image::Rgba([10, 200, 30, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        let hex: String = buf.iter().map(|b| format!("{b:02x}")).collect();
        let text = format!(
            r#"(kicad_wks (rect (name "") (start 103.6 35.02) (end 2 2))
                (bitmap (name "") (pos 90.15 27.92) (scale 0.5) (data "{hex}")))"#
        );
        let r = import(&text, "A4").expect("reads");
        assert_eq!(r.template.images.len(), 1);
        let im = &r.template.images[0];
        assert_eq!(im.px, [20, 10]);
        let w_mm = 20.0 / 300.0 * 25.4 * 0.5;
        assert!((im.w - (w_mm / MM) as f32).abs() < 0.01, "w {}", im.w);
        assert!((im.h - ((10.0 / 300.0 * 25.4 * 0.5) / MM) as f32).abs() < 0.01);
        // The anchor is the picture's top-left corner: the box runs from offset x - w to x.
        assert!((im.x + im.w - ((90.15 - 2.0) / MM) as f32).abs() < 0.01);
        assert!((im.y + im.h - ((27.92 - 2.0) / MM) as f32).abs() < 0.01);
        assert_eq!(crate::model::base64_decode(&im.data), Some(buf));
    }

    #[test]
    fn kicad_variables_and_legacy_codes_map_to_parameters() {
        let mut warn = vec![];
        assert_eq!(
            expand("${COMPANY} %C0 %C4 %S/%N %%", "A4", &mut warn),
            "[CompanyName] [CompanyName] [Comment4] [SheetNumber]/[SheetTotal] %"
        );
        assert_eq!(expand("${#} of ${##} ${PAPER}", "A3", &mut warn), "[SheetNumber] of [SheetTotal] A3");
        assert!(warn.is_empty());
        let _ = expand("${KICAD_VERSION} ${NOPE}", "A4", &mut warn);
        assert_eq!(warn.len(), 2, "unknown names are reported once each");
        assert_eq!(expand("50% done", "A4", &mut warn), "50% done", "a lone percent sign stays");
    }

    #[test]
    fn a_file_without_a_bottom_right_block_is_refused() {
        let text = r#"(kicad_wks (line (name "") (start 0 0 ltcorner) (end 5 0 ltcorner)))"#;
        assert!(import(text, "A4").is_err());
        assert!(import("(something)", "A4").is_err(), "not a worksheet");
    }

    #[test]
    fn a_worksheet_without_zone_ticks_has_no_frame() {
        let text = r#"(kicad_wks (setup (left_margin 5)) (rect (name "") (start 20 10) (end 2 2)) (tbtext "x" (pos 5 5)))"#;
        let r = import(text, "A4").expect("reads");
        assert_eq!(r.template.frame_style(), FrameStyle::None);
        assert_eq!(r.zones, [1, 1]);
        assert_eq!(r.template.margin, Some((5.0 / MM) as f32));
    }

    #[test]
    fn the_library_keeps_names_apart() {
        let dir = temp_dir("lib");
        let r = import(SMALL, "A4").expect("reads");
        let a = add_to_library(&dir, "Title A", &r.template, "one").unwrap();
        let b = add_to_library(&dir, "Title A", &r.template, "two").unwrap();
        let c = add_to_library(&dir, "Standard A4", &r.template, "three").unwrap();
        assert_eq!((a.as_str(), b.as_str()), ("Title A", "Title A (2)"));
        assert_eq!(c, "Standard A4 (2)", "a built-in name is taken too");
        let items = store::items(&dir, StoreKind::Templates);
        let saved: SheetTemplate = serde_json::from_value(items.iter().find(|i| i.name == "Title A (2)").unwrap().data.clone()).unwrap();
        assert_eq!(saved, r.template, "the template is saved as it was converted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_name_reads_the_file_name() {
        assert_eq!(default_name(Path::new("/x/ITS_Template.kicad_wks")), "ITS Template");
    }
}
