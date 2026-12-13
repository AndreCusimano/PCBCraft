//! Icons of the menu and Active Bar entries, by the entry's label. Every command shows its own picture: a
//! label listed here gets this icon in the menu rows (`ui_kit::menu_row`, the submenu rows) and in the Active
//! Bar drop-downs (`app::toolbar`), in place of the shared `ui_kit::Icon` / toolbar icon it was given. The same
//! label is the same command, so it has the same icon wherever it appears.
//!
//! Each icon is drawn on a 16 x 16 grid scaled to the rect it gets, from a few shared parts (a page, a folder,
//! a format tag, arrows, badges) so the families read alike: an export is a page with its format tag, an
//! import the same with a green arrow coming in.

use eframe::egui::{vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

const FG: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xd8);
const DIM: Color32 = Color32::from_rgb(0x8a, 0x8a, 0x8a);
const DARK: Color32 = Color32::from_rgb(0x34, 0x34, 0x34);
const PAPER: Color32 = Color32::from_rgb(0xe6, 0xe6, 0xe6);
const BLUE: Color32 = Color32::from_rgb(0x5a, 0x9a, 0xf0);
const GREEN: Color32 = Color32::from_rgb(0x5c, 0xc2, 0x6a);
const RED: Color32 = Color32::from_rgb(0xe0, 0x50, 0x40);
const YEL: Color32 = Color32::from_rgb(0xe8, 0xc8, 0x50);
const ORANGE: Color32 = Color32::from_rgb(0xe8, 0x8a, 0x30);
const COPPER: Color32 = Color32::from_rgb(0xd8, 0x96, 0x4a);
const BOARD: Color32 = Color32::from_rgb(0x2f, 0x7a, 0x44);
const PURPLE: Color32 = Color32::from_rgb(0xa8, 0x78, 0xe0);
const TEAL: Color32 = Color32::from_rgb(0x3c, 0xb0, 0xb0);
const KICAD: Color32 = Color32::from_rgb(0x31, 0x4c, 0xb0);
const ALTIUM: Color32 = Color32::from_rgb(0xc8, 0x6a, 0x20);

/// The painter of one icon: points are given on the 16 x 16 grid of `r`.
struct K<'a> {
    p: &'a Painter,
    o: Pos2,
    s: f32,
}

impl K<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.o + vec2(x, y) * self.s
    }
    fn line(&self, pts: &[(f32, f32)], col: Color32, w: f32) {
        self.p
            .add(Shape::line(pts.iter().map(|q| self.at(q.0, q.1)).collect(), Stroke::new(w * self.s, col)));
    }
    fn poly(&self, pts: &[(f32, f32)], fill: Color32) {
        self.p
            .add(Shape::convex_polygon(pts.iter().map(|q| self.at(q.0, q.1)).collect(), fill, Stroke::NONE));
    }
    fn closed(&self, pts: &[(f32, f32)], col: Color32, w: f32) {
        self.p.add(Shape::closed_line(
            pts.iter().map(|q| self.at(q.0, q.1)).collect(),
            Stroke::new(w * self.s, col),
        ));
    }
    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32, fill: Color32) {
        self.p.rect_filled(Rect::from_min_max(self.at(x0, y0), self.at(x1, y1)), 1.0 * self.s, fill);
    }
    fn frame(&self, x0: f32, y0: f32, x1: f32, y1: f32, col: Color32, w: f32) {
        self.p.rect_stroke(
            Rect::from_min_max(self.at(x0, y0), self.at(x1, y1)),
            1.0 * self.s,
            Stroke::new(w * self.s, col),
            StrokeKind::Middle,
        );
    }
    fn dashed(&self, x0: f32, y0: f32, x1: f32, y1: f32, col: Color32) {
        let r = [self.at(x0, y0), self.at(x1, y0), self.at(x1, y1), self.at(x0, y1), self.at(x0, y0)];
        self.p
            .extend(Shape::dashed_line(&r, Stroke::new(1.0 * self.s, col), 2.0 * self.s, 1.5 * self.s));
    }
    fn dot(&self, x: f32, y: f32, r: f32, fill: Color32) {
        self.p.circle_filled(self.at(x, y), r * self.s, fill);
    }
    fn ring(&self, x: f32, y: f32, r: f32, col: Color32, w: f32) {
        self.p.circle_stroke(self.at(x, y), r * self.s, Stroke::new(w * self.s, col));
    }
    fn text(&self, x: f32, y: f32, t: &str, size: f32, col: Color32) {
        self.p.text(self.at(x, y), Align2::CENTER_CENTER, t, FontId::proportional(size * self.s), col);
    }
    /// An arrow from (x0, y0) to (x1, y1) with its head at the end.
    fn arrow(&self, x0: f32, y0: f32, x1: f32, y1: f32, col: Color32, w: f32) {
        let d = vec2(x1 - x0, y1 - y0).normalized();
        let n = vec2(-d.y, d.x);
        let h = 2.6;
        let b = (x1 - d.x * h, y1 - d.y * h);
        self.line(&[(x0, y0), b], col, w);
        self.poly(
            &[(x1, y1), (b.0 + n.x * h * 0.7, b.1 + n.y * h * 0.7), (b.0 - n.x * h * 0.7, b.1 - n.y * h * 0.7)],
            col,
        );
    }
    /// A circular arrow around (x, y): a three-quarter arc ending in a head (clockwise when `cw`).
    fn turn(&self, x: f32, y: f32, r: f32, col: Color32, cw: bool) {
        let n = 14;
        let (a0, a1) = if cw {
            (-2.6_f32, 1.4_f32)
        } else {
            (2.6 + std::f32::consts::PI, 1.74 + std::f32::consts::PI)
        };
        let pts: Vec<(f32, f32)> = (0..=n)
            .map(|i| {
                let a = a0 + (a1 - a0) * i as f32 / n as f32;
                (x + r * a.cos(), y + r * a.sin())
            })
            .collect();
        self.line(&pts, col, 1.4);
        let (ex, ey) = pts[n];
        let (px, py) = pts[n - 1];
        let d = vec2(ex - px, ey - py).normalized();
        let nn = vec2(-d.y, d.x);
        self.poly(
            &[
                (ex + d.x * 2.2, ey + d.y * 2.2),
                (ex + nn.x * 1.8, ey + nn.y * 1.8),
                (ex - nn.x * 1.8, ey - nn.y * 1.8),
            ],
            col,
        );
    }

    // ---- parts ----

    /// A page with a folded corner, its body from x 3 to 13.
    fn page(&self) {
        self.poly(&[(3.0, 1.0), (10.0, 1.0), (13.0, 4.0), (13.0, 15.0), (3.0, 15.0)], DARK);
        self.closed(&[(3.0, 1.0), (10.0, 1.0), (13.0, 4.0), (13.0, 15.0), (3.0, 15.0)], PAPER, 1.0);
        self.line(&[(10.0, 1.0), (10.0, 4.0), (13.0, 4.0)], PAPER, 1.0);
    }
    /// Text lines on the page.
    fn page_lines(&self, col: Color32) {
        for y in [5.5, 8.0, 10.5] {
            self.line(&[(5.0, y), (11.0, y)], col, 1.0);
        }
    }
    /// A folder, its body from y 4 to 14.
    fn folder(&self, col: Color32) {
        self.poly(&[(1.0, 3.0), (6.0, 3.0), (7.5, 4.5), (15.0, 4.5), (15.0, 14.0), (1.0, 14.0)], col);
        self.line(&[(1.0, 6.5), (15.0, 6.5)], col.gamma_multiply(0.6), 1.0);
    }
    /// A format tag over the lower part of a page: coloured box with short text.
    fn tag(&self, t: &str, bg: Color32) {
        self.rect(1.0, 8.5, 15.0, 14.8, bg);
        let size = if t.chars().count() >= 4 { 5.0 } else { 6.0 };
        self.text(8.0, 11.7, t, size, Color32::WHITE);
    }
    /// An export: the page, a small blue arrow out at the top right, the format tag.
    fn fmt_out(&self, t: &str, bg: Color32) {
        self.page();
        self.arrow(9.0, 4.5, 15.5, 4.5, BLUE, 1.4);
        self.tag(t, bg);
    }
    /// An import: the page, a green arrow down into it at the top, the format tag.
    fn fmt_in(&self, t: &str, bg: Color32) {
        self.page();
        self.arrow(8.0, 0.0, 8.0, 6.5, GREEN, 1.6);
        self.tag(t, bg);
    }
    /// A folder with a format tag (whole projects).
    fn fmt_project(&self, t: &str, bg: Color32) {
        self.folder(YEL);
        self.tag(t, bg);
    }
    fn plus(&self, x: f32, y: f32, col: Color32) {
        self.dot(x, y, 3.4, DARK);
        self.line(&[(x - 2.2, y), (x + 2.2, y)], col, 1.6);
        self.line(&[(x, y - 2.2), (x, y + 2.2)], col, 1.6);
    }
    fn minus(&self, x: f32, y: f32, col: Color32) {
        self.dot(x, y, 3.4, DARK);
        self.line(&[(x - 2.2, y), (x + 2.2, y)], col, 1.8);
    }
    fn cross(&self, x: f32, y: f32, col: Color32) {
        self.dot(x, y, 3.4, DARK);
        self.line(&[(x - 2.0, y - 2.0), (x + 2.0, y + 2.0)], col, 1.6);
        self.line(&[(x - 2.0, y + 2.0), (x + 2.0, y - 2.0)], col, 1.6);
    }
    fn check(&self, x: f32, y: f32, col: Color32) {
        self.line(&[(x - 2.5, y), (x - 0.8, y + 2.0), (x + 2.8, y - 2.4)], col, 1.6);
    }
    fn pencil(&self, x: f32, y: f32) {
        self.line(&[(x - 3.0, y + 3.0), (x + 2.5, y - 2.5)], YEL, 2.2);
        self.poly(&[(x - 3.8, y + 3.8), (x - 3.4, y + 2.0), (x - 2.0, y + 3.4)], FG);
    }
    fn clock(&self, x: f32, y: f32) {
        self.dot(x, y, 3.6, DARK);
        self.ring(x, y, 3.0, FG, 1.1);
        self.line(&[(x, y - 1.8), (x, y), (x + 1.5, y + 0.8)], FG, 1.0);
    }
    fn gear(&self, x: f32, y: f32, r: f32, col: Color32) {
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::FRAC_PI_4;
            self.line(
                &[(x + r * 0.6 * a.cos(), y + r * 0.6 * a.sin()), (x + r * 1.15 * a.cos(), y + r * 1.15 * a.sin())],
                col,
                1.4,
            );
        }
        self.ring(x, y, r * 0.7, col, 1.4);
    }
    fn magnifier(&self, x: f32, y: f32, col: Color32) {
        self.ring(x, y, 3.0, col, 1.4);
        self.line(&[(x + 2.1, y + 2.1), (x + 4.8, y + 4.8)], col, 1.8);
    }
    /// A chip body with pins left and right.
    fn chip(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let mut y = y0 + 1.5;
        while y < y1 - 0.5 {
            self.line(&[(x0 - 1.5, y), (x0, y)], DIM, 1.0);
            self.line(&[(x1, y), (x1 + 1.5, y)], DIM, 1.0);
            y += 2.0;
        }
        self.rect(x0, y0, x1, y1, Color32::from_rgb(0x50, 0x50, 0x58));
        self.frame(x0, y0, x1, y1, FG, 0.8);
    }
    /// A small green board.
    fn board(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.rect(x0, y0, x1, y1, BOARD);
    }
    fn via(&self, x: f32, y: f32, r: f32) {
        self.dot(x, y, r, COPPER);
        self.dot(x, y, r * 0.45, DARK);
    }
    /// A copper track with a gap (unrouted).
    fn broken(&self, y: f32) {
        self.line(&[(1.0, y), (6.0, y)], COPPER, 2.0);
        self.line(&[(10.0, y), (15.0, y)], COPPER, 2.0);
        self.line(&[(6.0, y), (10.0, y)], DIM.gamma_multiply(0.7), 0.8);
    }
    /// A floppy disk.
    fn floppy(&self, x0: f32, y0: f32, w: f32, col: Color32) {
        let x1 = x0 + w;
        let y1 = y0 + w;
        self.rect(x0, y0, x1, y1, col);
        self.rect(x0 + w * 0.22, y0, x1 - w * 0.22, y0 + w * 0.32, PAPER);
        self.rect(x0 + w * 0.2, y1 - w * 0.4, x1 - w * 0.2, y1 - w * 0.08, DARK);
    }
    /// A window with a title bar.
    fn window(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.rect(x0, y0, x1, y1, DARK);
        self.rect(x0, y0, x1, y0 + 2.5, BLUE);
        self.frame(x0, y0, x1, y1, FG, 0.9);
    }
    /// The variant mark: one box branching to two.
    fn variant(&self) {
        self.rect(1.5, 6.0, 5.5, 10.0, BLUE);
        self.line(&[(5.5, 8.0), (8.0, 8.0), (8.0, 3.5), (10.0, 3.5)], FG, 1.0);
        self.line(&[(8.0, 8.0), (8.0, 12.5), (10.0, 12.5)], FG, 1.0);
        self.rect(10.0, 1.5, 14.0, 5.5, GREEN);
        self.rect(10.0, 10.5, 14.0, 14.5, ORANGE);
    }
    /// A book (a library).
    fn book(&self, x0: f32, y0: f32, col: Color32) {
        self.rect(x0, y0, x0 + 8.0, y0 + 10.0, col);
        self.line(&[(x0 + 1.5, y0), (x0 + 1.5, y0 + 10.0)], DARK, 1.0);
        self.rect(x0 + 3.0, y0 + 2.0, x0 + 7.0, y0 + 3.5, PAPER);
    }
    /// A speech bubble (messages).
    fn bubble(&self, col: Color32) {
        self.rect(1.0, 2.0, 15.0, 11.0, col);
        self.poly(&[(4.0, 10.5), (8.0, 10.5), (4.0, 14.5)], col);
        for x in [5.0, 8.0, 11.0] {
            self.dot(x, 6.5, 0.9, DARK);
        }
    }
    /// A schematic symbol: a box with pins (yellow schematic colours).
    fn symbol(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.rect(x0, y0, x1, y1, Color32::from_rgb(0x6a, 0x5a, 0x20));
        self.frame(x0, y0, x1, y1, YEL, 0.9);
        let mut y = y0 + 1.5;
        while y < y1 - 0.5 {
            self.line(&[(x0 - 2.0, y), (x0, y)], RED, 0.9);
            self.line(&[(x1, y), (x1 + 2.0, y)], RED, 0.9);
            y += 2.5;
        }
    }
    /// A footprint: pads in two rows and a silkscreen outline.
    fn footprint(&self, x0: f32, y0: f32) {
        self.frame(x0, y0, x0 + 8.0, y0 + 9.0, YEL, 0.8);
        for i in 0..3 {
            let y = y0 + 1.5 + i as f32 * 3.0;
            self.rect(x0 + 0.8, y, x0 + 3.0, y + 1.6, COPPER);
            self.rect(x0 + 5.0, y, x0 + 7.2, y + 1.6, COPPER);
        }
    }
    /// A red error marker.
    fn marker(&self, x: f32, y: f32) {
        self.dot(x, y, 3.0, RED);
        self.text(x, y - 0.1, "!", 5.5, Color32::WHITE);
    }
    /// A list of rows.
    fn list(&self, x0: f32, y0: f32, x1: f32, rows: usize, col: Color32) {
        for i in 0..rows {
            let y = y0 + i as f32 * 3.0;
            self.rect(x0, y, x0 + 1.6, y + 1.6, col);
            self.line(&[(x0 + 3.0, y + 0.8), (x1, y + 0.8)], FG, 1.0);
        }
    }
    /// A ruler along the bottom.
    fn ruler(&self, y: f32) {
        self.rect(1.0, y, 15.0, y + 4.0, YEL);
        for x in [3.0, 5.0, 7.0, 9.0, 11.0, 13.0] {
            let h = if x as i32 % 4 == 1 { 2.4 } else { 1.4 };
            self.line(&[(x, y), (x, y + h)], DARK, 0.8);
        }
    }
    /// A room: a dashed purple outline.
    fn room(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.rect(x0, y0, x1, y1, PURPLE.gamma_multiply(0.25));
        self.dashed(x0, y0, x1, y1, PURPLE);
    }
    /// A pin-head origin mark.
    fn origin(&self, x: f32, y: f32, col: Color32) {
        self.ring(x, y, 2.5, col, 1.2);
        self.line(&[(x - 4.5, y), (x + 4.5, y)], col, 1.0);
        self.line(&[(x, y - 4.5), (x, y + 4.5)], col, 1.0);
    }
}

/// The key of a label: its text without a trailing "..." and spaces.
fn key(label: &str) -> &str {
    label.trim().trim_end_matches("...").trim_end()
}

/// True when `label` has its own icon here.
#[cfg(test)]
fn has(label: &str) -> bool {
    let p = Painter::new(eframe::egui::Context::default(), eframe::egui::LayerId::background(), Rect::NOTHING);
    paint(&p, Rect::from_min_size(Pos2::ZERO, vec2(16.0, 16.0)), label)
}

/// Paints the icon of the entry `label` into `r` (a square). False, painting nothing, when the label has no
/// icon of its own here.
pub fn paint(p: &Painter, r: Rect, label: &str) -> bool {
    let k = K {
        p,
        o: r.min,
        s: r.width() / 16.0,
    };
    let name = key(label);
    // Undo / Redo carry the name of the step ("Undo Move"): the picture is the same.
    if name.starts_with("Undo") || name.starts_with("Nothing to Undo") || name.starts_with("Redo") || name.starts_with("Nothing to Redo") {
        return false;
    }
    // The Sync commands carry the project's name ("Update Schematics in Demo.PrjPcb").
    let name = ["Update Schematics", "Import Changes"]
        .into_iter()
        .find(|n| name.starts_with(n))
        .unwrap_or(name);
    // Project > Update PCB Document runs Import Changes (the same update, from the schematic side).
    let name = if name.starts_with("Update PCB Document") { "Import Changes" } else { name };
    match name {
        // ---- File ----
        "New" => {
            k.page();
            k.page_lines(DIM);
            k.plus(12.0, 12.0, GREEN);
        }
        "Close" => {
            k.page();
            k.page_lines(DIM);
            k.cross(12.0, 12.0, RED);
        }
        "Save As" => {
            k.floppy(1.0, 2.0, 11.0, BLUE);
            k.pencil(12.0, 11.0);
        }
        "Save Copy As" => {
            k.floppy(4.5, 1.0, 10.5, BLUE.gamma_multiply(0.55));
            k.floppy(1.0, 4.5, 10.5, BLUE);
        }
        "Import" => {
            k.page();
            k.arrow(-0.5, 8.0, 8.5, 8.0, GREEN, 2.0);
        }
        "Export" => {
            k.page();
            k.arrow(7.0, 8.0, 16.0, 8.0, BLUE, 2.0);
        }
        "Run Script" => {
            k.page();
            k.text(6.0, 5.5, "{ }", 5.5, PURPLE);
            k.poly(&[(8.0, 8.0), (14.5, 11.5), (8.0, 15.0)], GREEN);
        }
        "Recent Documents" => {
            k.page();
            k.page_lines(DIM);
            k.clock(11.5, 11.5);
        }
        "Recent Projects" => {
            k.folder(YEL);
            k.clock(11.5, 11.0);
        }
        "Recent Project Groups" => {
            k.poly(
                &[(3.0, 1.0), (7.0, 1.0), (8.0, 2.0), (14.0, 2.0), (14.0, 10.0), (3.0, 10.0)],
                YEL.gamma_multiply(0.5),
            );
            k.folder(YEL);
            k.clock(11.5, 11.0);
        }
        "Exit" => {
            k.frame(2.0, 1.5, 9.0, 14.5, FG, 1.2);
            k.dot(7.3, 8.0, 0.8, FG);
            k.arrow(7.0, 8.0, 15.5, 8.0, RED, 1.8);
        }
        "Open Project" => {
            k.folder(YEL);
            k.text(8.0, 9.8, "P", 6.5, DARK);
        }
        "Open Project Group" => {
            k.poly(
                &[(3.0, 1.0), (7.0, 1.0), (8.0, 2.0), (14.0, 2.0), (14.0, 10.0), (3.0, 10.0)],
                YEL.gamma_multiply(0.5),
            );
            k.folder(YEL);
            k.text(8.0, 9.8, "G", 6.5, DARK);
        }
        "Save Project As" => {
            k.folder(YEL);
            k.floppy(7.0, 7.0, 8.0, BLUE);
        }
        "Save Project Group As" => {
            k.poly(
                &[(3.0, 1.0), (7.0, 1.0), (8.0, 2.0), (14.0, 2.0), (14.0, 10.0), (3.0, 10.0)],
                YEL.gamma_multiply(0.5),
            );
            k.folder(YEL);
            k.floppy(7.0, 7.0, 8.0, BLUE);
        }
        "Export Project (zip)" => {
            k.rect(2.0, 2.0, 14.0, 14.0, ORANGE.gamma_multiply(0.8));
            for y in [3.0, 6.0, 9.0] {
                k.rect(7.0, y, 9.0, y + 1.5, DARK);
            }
            k.text(8.0, 12.0, "ZIP", 5.0, Color32::WHITE);
        }
        "Smart PDF" => k.fmt_out("PDF", RED),
        "Import Wizard" => {
            k.page();
            k.arrow(-0.5, 8.0, 8.5, 8.0, GREEN, 2.0);
            k.line(&[(11.0, 13.0), (15.0, 9.0)], YEL, 1.6);
            k.dot(15.0, 9.0, 1.2, PAPER);
        }
        "Output Job" => {
            k.page();
            k.list(5.0, 4.0, 11.5, 3, GREEN);
            k.gear(11.5, 12.0, 2.4, ORANGE);
        }

        // File > Import
        "KiCad Project" => k.fmt_project("KC", KICAD),
        "KiCad Symbol Library" => k.fmt_in("SYM", KICAD),
        "KiCad Footprint Library" => k.fmt_in("FP", KICAD),
        "KiCad Library" => k.fmt_out("KLIB", KICAD),
        "DXF Graphics" => k.fmt_in("DXF", PURPLE),
        "DXF Board Outline" => {
            k.page();
            k.arrow(8.0, 0.0, 8.0, 6.5, GREEN, 1.6);
            k.rect(1.0, 8.5, 15.0, 14.8, PURPLE);
            k.frame(3.5, 10.0, 12.5, 13.5, Color32::WHITE, 1.0);
        }
        "Specctra Session (SES)" => k.fmt_in("SES", TEAL),
        "IDF Board" => k.fmt_in("IDF", BOARD),
        "Altium Project" => k.fmt_project("AD", ALTIUM),
        "Altium Library" => k.fmt_out("ALIB", ALTIUM),

        // File > Export
        "Gerber X2" => k.fmt_out("GBR", BOARD),
        "Excellon Drill" => k.fmt_out("DRL", Color32::from_rgb(0x70, 0x70, 0x78)),
        "ODB++" => k.fmt_out("ODB", TEAL),
        "IPC-2581" => k.fmt_out("2581", BLUE),
        "IPC-D-356 Netlist" => k.fmt_out("356", Color32::from_rgb(0x38, 0x68, 0xb0)),
        "Pick and Place" => k.fmt_out("XY", Color32::from_rgb(0x8a, 0x6a, 0x30)),
        "Test Point Report" => k.fmt_out("TP", Color32::from_rgb(0x9a, 0x40, 0x80)),
        "Netlist (JSON)" => k.fmt_out("{ }", Color32::from_rgb(0x50, 0x50, 0x58)),
        "Netlist (CSV)" => k.fmt_out("CSV", GREEN.gamma_multiply(0.8)),
        "Netlist (SPICE)" => k.fmt_out("SPI", Color32::from_rgb(0x60, 0x40, 0xa0)),
        "Schematic PDF" => {
            k.fmt_out("PDF", RED);
            k.line(&[(4.5, 3.0), (7.5, 3.0), (7.5, 6.5)], YEL, 1.0);
        }
        "Board PDF" => {
            k.fmt_out("PDF", RED);
            k.board(4.5, 2.5, 8.5, 7.0);
        }
        "STEP 3D Model" => k.fmt_out("3D", Color32::from_rgb(0x40, 0x80, 0x90)),
        "DXF" => k.fmt_out("DXF", PURPLE),
        "IDF" => k.fmt_out("IDF", BOARD),
        "Specctra Design (DSN)" => k.fmt_out("DSN", TEAL),
        "Component Library" => k.fmt_out("LIB", Color32::from_rgb(0x30, 0x90, 0x60)),

        // ---- Edit ----
        "Copy As Text" => {
            k.frame(5.0, 1.0, 14.0, 11.0, DIM, 1.0);
            k.rect(2.0, 4.0, 11.0, 15.0, DARK);
            k.frame(2.0, 4.0, 11.0, 15.0, PAPER, 1.0);
            k.text(6.5, 9.5, "T", 8.0, BLUE);
        }
        "Paste Array" => {
            k.rect(2.0, 2.0, 12.0, 15.0, Color32::from_rgb(0x8a, 0x6a, 0x40));
            k.rect(5.0, 1.0, 9.0, 3.0, DIM);
            for (x, y) in [(5.0, 6.0), (9.0, 6.0), (5.0, 10.5), (9.0, 10.5)] {
                k.rect(x, y, x + 2.5, y + 2.5, PAPER);
            }
            k.line(&[(13.0, 6.0), (15.5, 6.0)], GREEN, 1.0);
            k.line(&[(13.0, 9.0), (15.5, 9.0)], GREEN, 1.0);
            k.line(&[(13.0, 12.0), (15.5, 12.0)], GREEN, 1.0);
        }
        "Select All" => {
            k.dashed(1.0, 1.0, 15.0, 15.0, BLUE);
            for (x, y) in [(3.5, 3.5), (9.0, 3.5), (3.5, 9.0), (9.0, 9.0)] {
                k.rect(x, y, x + 3.5, y + 3.5, BLUE);
            }
        }
        "Deselect All" => {
            k.dashed(1.0, 1.0, 15.0, 15.0, DIM);
            k.rect(4.0, 4.0, 8.0, 8.0, DIM);
            k.cross(11.0, 11.0, RED);
        }
        "Delete" => {
            k.rect(4.0, 4.0, 12.0, 15.0, DIM);
            k.rect(2.5, 2.5, 13.5, 4.0, FG);
            k.rect(6.5, 1.0, 9.5, 2.5, FG);
            for x in [6.0, 8.0, 10.0] {
                k.line(&[(x, 6.0), (x, 13.0)], DARK, 0.9);
            }
        }
        "Duplicate" => {
            k.rect(1.0, 1.0, 9.0, 9.0, BLUE);
            k.rect(5.5, 5.5, 13.5, 13.5, BLUE.gamma_multiply(0.6));
            k.plus(12.0, 12.0, GREEN);
        }
        "Rotate Selection" => {
            k.rect(5.0, 5.0, 11.0, 11.0, BLUE.gamma_multiply(0.6));
            k.turn(8.0, 8.0, 6.0, FG, true);
        }
        "Mirror X" => {
            k.line(&[(8.0, 1.0), (8.0, 15.0)], RED, 1.0);
            k.poly(&[(6.5, 4.0), (6.5, 12.0), (1.5, 12.0)], BLUE);
            k.closed(&[(9.5, 4.0), (9.5, 12.0), (14.5, 12.0)], BLUE, 1.0);
        }
        "Mirror Y" => {
            k.line(&[(1.0, 8.0), (15.0, 8.0)], RED, 1.0);
            k.poly(&[(4.0, 6.5), (12.0, 6.5), (12.0, 1.5)], BLUE);
            k.closed(&[(4.0, 9.5), (12.0, 9.5), (12.0, 14.5)], BLUE, 1.0);
        }
        "Align" => {
            k.line(&[(2.0, 1.0), (2.0, 15.0)], FG, 1.2);
            k.rect(3.0, 3.0, 13.0, 6.0, BLUE);
            k.rect(3.0, 9.0, 9.0, 12.0, BLUE);
        }
        "Left" => {
            k.line(&[(2.0, 1.0), (2.0, 15.0)], RED, 1.2);
            k.rect(3.0, 3.0, 13.0, 6.0, BLUE);
            k.rect(3.0, 9.5, 9.0, 12.5, BLUE);
        }
        "Right" => {
            k.line(&[(14.0, 1.0), (14.0, 15.0)], RED, 1.2);
            k.rect(3.0, 3.0, 13.0, 6.0, BLUE);
            k.rect(7.0, 9.5, 13.0, 12.5, BLUE);
        }
        "Top" => {
            k.line(&[(1.0, 2.0), (15.0, 2.0)], RED, 1.2);
            k.rect(3.0, 3.0, 6.0, 13.0, BLUE);
            k.rect(9.5, 3.0, 12.5, 9.0, BLUE);
        }
        "Bottom" => {
            k.line(&[(1.0, 14.0), (15.0, 14.0)], RED, 1.2);
            k.rect(3.0, 3.0, 6.0, 13.0, BLUE);
            k.rect(9.5, 7.0, 12.5, 13.0, BLUE);
        }
        "Horizontal Centres" => {
            k.line(&[(8.0, 1.0), (8.0, 15.0)], RED, 1.2);
            k.rect(3.0, 3.0, 13.0, 6.0, BLUE);
            k.rect(5.0, 9.5, 11.0, 12.5, BLUE);
        }
        "Vertical Centres" => {
            k.line(&[(1.0, 8.0), (15.0, 8.0)], RED, 1.2);
            k.rect(3.0, 3.0, 6.0, 13.0, BLUE);
            k.rect(9.5, 5.0, 12.5, 11.0, BLUE);
        }
        "Distribute Horizontally" => {
            for x in [1.5, 6.5, 11.5] {
                k.rect(x, 4.0, x + 3.0, 12.0, BLUE);
            }
            k.arrow(5.0, 14.5, 1.0, 14.5, FG, 0.9);
            k.arrow(11.0, 14.5, 15.0, 14.5, FG, 0.9);
        }
        "Distribute Vertically" => {
            for y in [1.5, 6.5, 11.5] {
                k.rect(4.0, y, 12.0, y + 3.0, BLUE);
            }
            k.arrow(14.5, 5.0, 14.5, 1.0, FG, 0.9);
            k.arrow(14.5, 11.0, 14.5, 15.0, FG, 0.9);
        }
        "Jump" => {
            k.line(&[(2.0, 13.0), (4.0, 5.0), (9.0, 3.0)], FG, 1.3);
            k.arrow(8.0, 3.2, 13.0, 6.0, FG, 1.3);
            k.ring(13.0, 11.0, 2.5, RED, 1.3);
            k.dot(13.0, 11.0, 0.9, RED);
        }
        "Location" => {
            k.origin(8.0, 8.0, FG);
            k.dot(8.0, 8.0, 1.2, RED);
        }
        "Component" => {
            k.chip(4.0, 2.0, 12.0, 11.0);
            k.arrow(8.0, 16.0, 8.0, 11.5, GREEN, 1.4);
        }
        "Net" => {
            k.line(&[(1.0, 4.0), (8.0, 4.0), (8.0, 12.0), (15.0, 12.0)], GREEN, 1.6);
            k.dot(8.0, 8.0, 1.6, GREEN);
            k.line(&[(8.0, 8.0), (15.0, 8.0)], GREEN, 1.6);
        }
        "Pad" => {
            k.rect(3.0, 4.0, 13.0, 12.0, COPPER);
            k.dot(8.0, 8.0, 2.0, DARK);
            k.text(8.0, 14.6, "1", 4.5, FG);
        }
        "Selection Memory" => {
            k.dashed(1.0, 1.0, 11.0, 11.0, BLUE);
            k.rect(8.0, 8.0, 15.0, 15.0, DARK);
            k.text(11.5, 11.5, "M", 6.0, YEL);
        }
        "Store" => {
            k.dashed(1.0, 1.0, 10.0, 8.0, BLUE);
            k.rect(4.0, 11.0, 15.0, 15.0, DIM);
            k.arrow(10.0, 5.0, 10.0, 12.0, GREEN, 1.4);
        }
        "Recall" => {
            k.dashed(6.0, 1.0, 15.0, 8.0, BLUE);
            k.rect(1.0, 11.0, 12.0, 15.0, DIM);
            k.arrow(6.0, 12.0, 6.0, 4.5, BLUE, 1.4);
        }
        "Clear All" => {
            k.rect(1.0, 9.0, 12.0, 15.0, DIM);
            k.cross(12.0, 5.0, RED);
        }
        "Selected Objects" => {
            k.dashed(1.0, 1.0, 10.0, 10.0, BLUE);
            k.rect(3.5, 3.5, 7.5, 7.5, BLUE);
            k.magnifier(9.5, 9.5, FG);
        }

        // ---- View ----
        "Fit Document" => {
            k.page();
            for (x, y, dx, dy) in [(1.0, 1.0, 1.0, 1.0), (15.0, 1.0, -1.0, 1.0), (1.0, 15.0, 1.0, -1.0), (15.0, 15.0, -1.0, -1.0)] {
                k.line(&[(x + dx * 3.0, y), (x, y), (x, y + dy * 3.0)], BLUE, 1.4);
            }
        }
        "2D Layout Mode" => {
            k.board(1.0, 3.0, 15.0, 13.0);
            k.text(8.0, 8.0, "2D", 7.0, Color32::WHITE);
        }
        "3D Layout Mode" => {
            k.poly(&[(8.0, 1.5), (14.5, 4.5), (8.0, 7.5), (1.5, 4.5)], BOARD.gamma_multiply(1.4));
            k.poly(&[(1.5, 4.5), (8.0, 7.5), (8.0, 14.5), (1.5, 11.5)], BOARD);
            k.poly(&[(8.0, 7.5), (14.5, 4.5), (14.5, 11.5), (8.0, 14.5)], BOARD.gamma_multiply(0.7));
        }
        "Assembly View" => {
            k.frame(1.0, 2.0, 15.0, 14.0, FG, 1.0);
            k.frame(3.0, 4.0, 8.0, 9.0, DIM, 0.9);
            k.frame(10.0, 4.0, 13.0, 12.0, DIM, 0.9);
            k.text(5.5, 11.5, "U1", 4.5, FG);
        }
        "Panels" => {
            k.window(1.0, 1.5, 15.0, 14.5);
            k.rect(2.0, 4.5, 5.5, 13.5, BLUE.gamma_multiply(0.5));
            k.rect(10.5, 4.5, 14.0, 13.5, BLUE.gamma_multiply(0.5));
        }
        "Projects" => {
            k.line(&[(3.0, 3.0), (3.0, 13.0)], DIM, 1.0);
            k.rect(1.5, 1.5, 6.5, 4.5, YEL);
            for y in [7.0, 11.0] {
                k.line(&[(3.0, y + 1.0), (5.0, y + 1.0)], DIM, 1.0);
                k.rect(5.5, y, 14.0, y + 2.5, FG);
            }
        }
        "PCB" => {
            k.window(1.0, 1.5, 15.0, 14.5);
            k.list(3.0, 6.0, 13.0, 3, GREEN);
        }
        "Properties" => {
            for (y, x) in [(3.5, 5.0), (8.0, 10.0), (12.5, 7.0)] {
                k.line(&[(1.5, y), (14.5, y)], FG, 1.0);
                k.rect(x - 1.5, y - 2.0, x + 1.5, y + 2.0, BLUE);
            }
        }
        "Messages" => k.bubble(BLUE),
        "Components" => {
            k.chip(3.0, 1.5, 9.0, 8.5);
            k.list(3.0, 10.5, 15.0, 2, BLUE);
        }
        "View Configuration" => {
            for (y, c) in [(10.0, BOARD), (7.0, COPPER), (4.0, RED)] {
                k.poly(&[(1.0, y), (8.0, y - 3.0), (15.0, y), (8.0, y + 3.0)], c);
            }
            k.dot(8.0, 13.5, 1.6, PAPER);
        }
        "Toggle Units" => {
            k.ruler(9.5);
            k.text(4.5, 4.5, "mm", 5.5, FG);
            k.text(12.0, 4.5, "in", 5.5, FG);
            k.line(&[(7.8, 2.5), (8.8, 6.5)], DIM, 0.8);
        }
        "Cross Probe Next Message" => {
            k.bubble(BLUE.gamma_multiply(0.7));
            k.arrow(7.0, 13.5, 15.5, 13.5, GREEN, 1.6);
        }
        "Cross Probe Previous Message" => {
            k.bubble(BLUE.gamma_multiply(0.7));
            k.arrow(15.0, 13.5, 6.5, 13.5, ORANGE, 1.6);
        }

        // ---- Project ----
        "Add New to Project" => {
            k.folder(YEL);
            k.plus(12.0, 11.5, GREEN);
        }
        "Remove from Project" => {
            k.folder(YEL);
            k.minus(12.0, 11.5, RED);
        }
        "Project Documents" => {
            for (x, y) in [(5.0, 1.0), (3.0, 3.0), (1.0, 5.0)] {
                k.rect(x, y, x + 9.0, y + 10.0, DARK);
                k.frame(x, y, x + 9.0, y + 10.0, PAPER, 0.9);
            }
            k.page_lines(DIM);
        }
        "Close Project Documents" => {
            for (x, y) in [(4.0, 1.0), (1.0, 4.0)] {
                k.rect(x, y, x + 9.0, y + 10.0, DARK);
                k.frame(x, y, x + 9.0, y + 10.0, PAPER, 0.9);
            }
            k.cross(12.0, 12.0, RED);
        }
        "Close Project" => {
            k.folder(YEL);
            k.cross(12.0, 11.5, RED);
        }
        "Add Variant" => {
            k.variant();
            k.plus(4.0, 13.0, GREEN);
        }
        "Rename Variant" => {
            k.variant();
            k.pencil(4.0, 12.5);
        }
        "Remove Variant" => {
            k.variant();
            k.minus(4.0, 13.0, RED);
        }
        "Local History" => {
            k.turn(8.0, 8.0, 6.0, FG, false);
            k.line(&[(8.0, 4.5), (8.0, 8.0), (10.5, 9.5)], BLUE, 1.2);
        }
        "Project Packager" => {
            k.poly(
                &[(1.5, 5.0), (8.0, 2.0), (14.5, 5.0), (14.5, 12.0), (8.0, 15.0), (1.5, 12.0)],
                Color32::from_rgb(0xa0, 0x78, 0x48),
            );
            k.line(&[(1.5, 5.0), (8.0, 8.0), (14.5, 5.0)], DARK, 1.0);
            k.line(&[(8.0, 8.0), (8.0, 15.0)], DARK, 1.0);
        }
        "Rename" => {
            k.frame(1.0, 4.0, 15.0, 12.0, FG, 1.0);
            k.text(6.0, 8.0, "ab", 6.5, FG);
            k.line(&[(11.0, 5.5), (11.0, 10.5)], BLUE, 1.2);
        }
        "Explore" => {
            k.folder(YEL);
            k.magnifier(9.5, 9.0, DARK);
        }
        "Project Library" => {
            k.book(1.0, 3.0, GREEN);
            k.book(6.0, 3.0, BLUE);
        }

        // ---- Help ----
        "Shortcut Keys" => {
            k.rect(1.0, 4.0, 15.0, 13.0, DIM);
            for (x, y) in [(2.5, 5.5), (5.5, 5.5), (8.5, 5.5), (11.5, 5.5), (2.5, 8.5), (5.5, 8.5), (8.5, 8.5), (11.5, 8.5)] {
                k.rect(x, y, x + 2.0, y + 2.0, DARK);
            }
            k.rect(4.5, 11.0, 11.5, 12.2, DARK);
        }
        "New in PCBCraft" => {
            let pts: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    let r = if i % 2 == 0 { 7.0 } else { 3.0 };
                    (8.0 + r * a.cos(), 8.5 + r * a.sin())
                })
                .collect();
            for i in 0..10 {
                k.poly(&[(8.0, 8.5), pts[i], pts[(i + 1) % 10]], YEL);
            }
        }
        "Exploring PCBCraft" => {
            k.ring(8.0, 8.0, 6.5, FG, 1.2);
            k.poly(&[(8.0, 2.5), (9.6, 8.0), (6.4, 8.0)], RED);
            k.poly(&[(8.0, 13.5), (9.6, 8.0), (6.4, 8.0)], PAPER);
        }
        "About" => {
            k.dot(8.0, 8.0, 7.0, BLUE);
            k.dot(8.0, 4.5, 1.2, Color32::WHITE);
            k.line(&[(8.0, 7.0), (8.0, 12.5)], Color32::WHITE, 2.0);
        }

        // ---- Tools (schematic) ----
        "Hierarchy Report" => {
            k.rect(5.5, 1.0, 10.5, 4.5, YEL);
            k.line(&[(8.0, 4.5), (8.0, 7.0), (3.5, 7.0), (3.5, 9.5)], FG, 1.0);
            k.line(&[(8.0, 7.0), (12.5, 7.0), (12.5, 9.5)], FG, 1.0);
            k.rect(1.0, 9.5, 6.0, 13.5, YEL.gamma_multiply(0.7));
            k.rect(10.0, 9.5, 15.0, 13.5, YEL.gamma_multiply(0.7));
        }
        "Place Probe" => {
            k.line(&[(3.0, 14.0), (10.0, 7.0)], FG, 1.2);
            k.line(&[(9.0, 8.0), (14.0, 3.0)], RED, 3.0);
            k.dot(3.0, 14.0, 1.2, YEL);
        }
        "Annotate Schematics Quietly" => {
            k.symbol(4.0, 3.0, 12.0, 11.0);
            k.text(8.0, 7.0, "R1", 5.0, FG);
            k.check(12.0, 13.0, GREEN);
        }
        "Reset Schematic Designators" => {
            k.symbol(4.0, 3.0, 12.0, 11.0);
            k.text(8.0, 7.0, "R?", 5.0, FG);
            k.turn(12.0, 12.5, 2.8, RED, false);
        }
        "Increment Part Number" => {
            k.symbol(3.0, 2.0, 10.0, 10.0);
            k.text(6.5, 6.0, "A", 6.0, FG);
            k.text(12.0, 12.5, "+1", 6.0, GREEN);
        }
        "Parameter Manager" => {
            k.frame(1.0, 2.0, 15.0, 14.0, FG, 1.0);
            k.line(&[(1.0, 6.0), (15.0, 6.0)], FG, 0.8);
            k.line(&[(1.0, 10.0), (15.0, 10.0)], FG, 0.8);
            k.line(&[(6.0, 2.0), (6.0, 14.0)], FG, 0.8);
            k.rect(1.0, 2.0, 15.0, 6.0, BLUE.gamma_multiply(0.6));
            k.text(10.5, 12.0, "=", 6.0, YEL);
        }
        "Update From Libraries" => {
            k.book(1.0, 2.0, GREEN);
            k.turn(11.5, 10.5, 3.2, BLUE, true);
        }
        "Update Selected From Libraries" => {
            k.book(1.0, 2.0, GREEN);
            k.dashed(8.0, 6.5, 15.0, 14.5, BLUE);
            k.turn(11.5, 10.5, 2.2, BLUE, true);
        }
        "Make Schematic Library" => {
            k.symbol(3.0, 2.0, 9.0, 8.0);
            k.book(7.0, 6.0, GREEN);
        }
        "Make PCB Library" => {
            k.footprint(1.0, 1.0);
            k.book(7.0, 6.0, GREEN);
        }
        "Signal Integrity" => {
            k.rect(1.0, 2.0, 15.0, 14.0, DARK);
            k.line(&[(1.5, 11.0), (4.0, 11.0), (5.5, 4.0), (10.0, 4.0), (11.5, 11.0), (14.5, 11.0)], GREEN, 1.2);
            k.line(&[(1.5, 4.0), (4.0, 4.0), (5.5, 11.0), (10.0, 11.0), (11.5, 4.0), (14.5, 4.0)], YEL, 1.2);
        }

        // ---- Design / Tools (board) ----
        "Rules" => {
            k.page();
            k.check(6.0, 5.5, GREEN);
            k.check(6.0, 10.5, GREEN);
            k.line(&[(8.5, 5.5), (11.5, 5.5)], FG, 1.0);
            k.line(&[(8.5, 10.5), (11.5, 10.5)], FG, 1.0);
        }
        "Rule Wizard" => {
            k.line(&[(2.0, 14.0), (10.0, 6.0)], FG, 1.8);
            k.dot(10.5, 5.5, 1.4, YEL);
            for (x, y) in [(13.5, 2.5), (14.5, 7.0), (9.5, 1.5)] {
                k.dot(x, y, 0.9, YEL);
            }
        }
        "Classes" => {
            for (i, c) in [RED, GREEN, BLUE].into_iter().enumerate() {
                let y = 2.0 + i as f32 * 4.5;
                k.poly(&[(2.0, y), (11.0, y), (14.0, y + 1.75), (11.0, y + 3.5), (2.0, y + 3.5)], c);
            }
        }
        "Create xSignals From Selected Components" => {
            k.chip(1.5, 2.0, 5.5, 10.0);
            k.chip(10.5, 2.0, 14.5, 10.0);
            k.line(&[(7.0, 6.0), (9.0, 6.0)], GREEN, 1.4);
            k.text(8.0, 13.0, "xS", 5.5, GREEN);
        }
        "Layer Stack Manager" => {
            for (y, c) in [(2.0, COPPER), (5.0, BOARD), (8.0, COPPER), (11.0, BOARD)] {
                k.rect(1.0, y, 15.0, y + 2.2, c);
            }
            k.rect(1.0, 14.0, 15.0, 15.0, COPPER);
        }
        "Define Board Size" => {
            k.board(1.0, 4.0, 15.0, 12.0);
            k.arrow(8.0, 2.0, 1.0, 2.0, FG, 0.8);
            k.arrow(8.0, 2.0, 15.0, 2.0, FG, 0.8);
            k.arrow(8.0, 14.0, 8.0, 14.0, FG, 0.0);
        }
        "Redefine Board Shape" => {
            k.poly(&[(2.0, 3.0), (11.0, 3.0), (14.0, 7.0), (14.0, 13.0), (2.0, 13.0)], BOARD);
            for (x, y) in [(2.0, 3.0), (11.0, 3.0), (14.0, 7.0), (14.0, 13.0), (2.0, 13.0)] {
                k.rect(x - 1.0, y - 1.0, x + 1.0, y + 1.0, PAPER);
            }
        }
        "Reset to Rectangle" => {
            k.board(1.0, 3.0, 12.0, 12.0);
            k.turn(12.0, 12.0, 3.0, ORANGE, false);
        }
        "Set Origin" => k.origin(7.0, 9.0, YEL),
        "Reset Origin" => {
            k.origin(7.0, 9.0, YEL);
            k.turn(12.5, 4.0, 2.6, RED, false);
        }
        "Board Planning" => {
            k.board(1.0, 2.0, 15.0, 14.0);
            k.rect(2.5, 3.5, 8.0, 8.0, BLUE.gamma_multiply(0.7));
            k.rect(9.0, 3.5, 13.5, 12.5, ORANGE.gamma_multiply(0.7));
            k.rect(2.5, 9.0, 8.0, 12.5, PURPLE.gamma_multiply(0.7));
        }
        "Place Selected Components" => {
            k.board(5.0, 6.0, 15.0, 15.0);
            k.dashed(1.0, 1.0, 7.0, 6.0, BLUE);
            k.arrow(5.0, 5.0, 10.0, 10.0, FG, 1.2);
        }
        "Place Component" => {
            k.chip(3.0, 2.0, 10.0, 11.0);
            k.plus(12.0, 12.0, GREEN);
        }
        "Auto Place Selected" => {
            k.board(1.0, 4.0, 15.0, 15.0);
            k.chip(3.0, 6.0, 6.0, 12.0);
            k.chip(9.5, 6.0, 12.5, 12.0);
            k.dot(13.0, 2.0, 1.2, YEL);
            k.dot(10.0, 1.5, 0.8, YEL);
        }
        "Copy Room Format" => {
            k.room(1.0, 1.0, 8.0, 8.0);
            k.room(8.0, 8.0, 15.0, 15.0);
            k.arrow(6.0, 6.0, 10.0, 10.0, FG, 1.2);
        }
        "Reset Error Markers" => {
            k.marker(6.0, 6.0);
            k.rect(8.0, 10.0, 15.0, 14.0, Color32::from_rgb(0xe0, 0x90, 0xa0));
            k.rect(8.0, 10.0, 10.5, 14.0, BLUE);
        }
        "Browse Violations" => {
            k.list(1.0, 3.0, 10.0, 3, RED);
            k.magnifier(10.5, 10.0, FG);
        }
        "Board Information" => {
            k.board(1.0, 2.0, 15.0, 14.0);
            k.dot(8.0, 8.0, 4.5, BLUE);
            k.dot(8.0, 6.0, 0.9, Color32::WHITE);
            k.line(&[(8.0, 7.5), (8.0, 11.0)], Color32::WHITE, 1.4);
        }
        "Net Lengths" => {
            k.line(&[(1.0, 4.0), (8.0, 4.0), (12.0, 8.0), (15.0, 8.0)], COPPER, 2.0);
            k.ruler(11.0);
        }
        "Differential Pairs" => {
            k.line(&[(1.0, 4.0), (7.0, 4.0), (11.0, 8.0), (15.0, 8.0)], COPPER, 1.6);
            k.line(&[(1.0, 7.0), (6.0, 7.0), (10.0, 11.0), (15.0, 11.0)], COPPER, 1.6);
            k.text(3.5, 12.5, "±", 6.0, FG);
        }
        "Test Points" => {
            k.via(6.0, 10.0, 3.0);
            k.line(&[(8.0, 8.0), (14.0, 2.0)], RED, 2.0);
            k.text(12.5, 12.5, "TP", 5.0, FG);
        }

        // ---- Active Bar: routing ----
        "Auto Route All" => {
            k.board(1.0, 1.0, 15.0, 15.0);
            k.line(&[(3.0, 4.0), (8.0, 4.0), (11.0, 7.0), (13.0, 7.0)], COPPER, 1.2);
            k.line(&[(3.0, 8.0), (6.0, 8.0), (9.0, 11.0), (13.0, 11.0)], COPPER, 1.2);
            k.text(4.5, 12.5, "A", 5.5, YEL);
        }
        "Auto Route Selected" => {
            k.dashed(1.0, 1.0, 15.0, 15.0, BLUE);
            k.line(&[(3.0, 5.0), (8.0, 5.0), (11.0, 8.0), (13.0, 8.0)], COPPER, 1.4);
            k.text(5.0, 11.5, "A", 5.5, YEL);
        }
        "Route Bus" => {
            for i in 0..3 {
                let d = i as f32 * 3.0;
                k.line(
                    &[(1.0, 3.0 + d), (7.0 - d * 0.5, 3.0 + d), (13.0 - d, 9.0 + d * 0.0 + d * 0.5), (13.0 - d, 15.0)],
                    COPPER,
                    1.3,
                );
            }
        }
        "Fanout Selected Components" => {
            k.chip(5.0, 4.0, 11.0, 12.0);
            for (x, y, vx, vy) in [(3.5, 5.5, 1.5, 2.5), (12.5, 5.5, 14.5, 2.5), (3.5, 10.5, 1.5, 13.5), (12.5, 10.5, 14.5, 13.5)] {
                k.line(&[(x, y), (vx, vy)], COPPER, 1.0);
                k.via(vx, vy, 1.3);
            }
        }
        "BGA Escape Selected Component" => {
            for x in [3.0, 6.0, 9.0] {
                for y in [3.0, 6.0, 9.0] {
                    k.dot(x, y, 1.0, COPPER);
                }
            }
            k.line(&[(9.0, 3.0), (14.0, 3.0)], COPPER, 1.0);
            k.line(&[(9.0, 6.0), (11.0, 8.0), (14.0, 8.0)], COPPER, 1.0);
            k.line(&[(9.0, 9.0), (11.0, 13.0), (14.0, 13.0)], COPPER, 1.0);
            k.line(&[(3.0, 9.0), (3.0, 14.0)], COPPER, 1.0);
        }
        "Clean Up Tracks" => {
            k.line(&[(1.0, 11.0), (7.0, 11.0), (11.0, 7.0)], COPPER, 1.8);
            k.line(&[(11.0, 7.0), (12.5, 5.5)], DIM, 1.0);
            for (x, y) in [(12.0, 2.0), (14.5, 4.0), (14.0, 1.0)] {
                k.dot(x, y, 0.8, YEL);
            }
            k.check(5.0, 5.0, GREEN);
        }
        "Equalize Net Lengths" => {
            k.line(&[(1.0, 3.0), (15.0, 3.0)], COPPER, 1.4);
            k.line(
                &[
                    (1.0, 7.0),
                    (5.0, 7.0),
                    (6.0, 5.5),
                    (7.5, 8.5),
                    (9.0, 5.5),
                    (10.5, 8.5),
                    (11.5, 7.0),
                    (15.0, 7.0),
                ],
                COPPER,
                1.2,
            );
            k.text(8.0, 12.5, "=", 9.0, GREEN);
        }
        "Slice Tracks" => {
            k.line(&[(1.0, 8.0), (15.0, 8.0)], COPPER, 2.4);
            k.line(&[(6.0, 2.0), (10.0, 14.0)], RED, 1.2);
        }
        "Un-Route Net" => {
            k.broken(4.0);
            k.broken(11.0);
            k.line(&[(6.0, 4.0), (6.0, 11.0)], COPPER, 1.0);
        }
        "Un-Route Component" => {
            k.chip(5.5, 2.0, 10.5, 8.0);
            k.broken(12.5);
        }
        "Un-Route Connection" => {
            k.via(2.5, 8.0, 1.8);
            k.via(13.5, 8.0, 1.8);
            k.line(&[(4.0, 8.0), (6.5, 8.0)], COPPER, 1.8);
            k.line(&[(9.5, 8.0), (12.0, 8.0)], COPPER, 1.8);
        }
        "Un-Route All" => {
            k.board(1.0, 1.0, 15.0, 15.0);
            k.broken(5.0);
            k.broken(10.0);
            k.cross(12.0, 12.5, RED);
        }
        "Add Shielding to Net" => {
            k.line(&[(1.0, 8.0), (15.0, 8.0)], COPPER, 1.8);
            for x in [3.0, 8.0, 13.0] {
                k.via(x, 3.0, 1.3);
                k.via(x, 13.0, 1.3);
            }
        }
        "Stitching Groups" => {
            k.list(1.0, 2.5, 8.0, 3, BLUE);
            for (x, y) in [(11.0, 3.0), (14.0, 3.0), (11.0, 6.5), (14.0, 6.5), (12.5, 10.0)] {
                k.via(x, y, 1.2);
            }
        }
        "Update Schematics" => {
            k.board(9.0, 1.0, 15.0, 7.0);
            k.symbol(3.0, 9.0, 8.0, 14.5);
            k.arrow(10.0, 8.0, 7.0, 11.0, GREEN, 1.4);
        }
        "Import Changes" => {
            k.symbol(3.0, 1.5, 8.0, 7.0);
            k.board(9.0, 9.0, 15.0, 15.0);
            k.arrow(6.0, 8.0, 9.5, 11.5, BLUE, 1.4);
        }
        "Fit All Objects" => {
            k.rect(4.0, 5.0, 8.0, 9.0, BLUE);
            k.rect(9.0, 8.0, 12.0, 11.0, GREEN);
            for (x, y, dx, dy) in [(1.0, 1.0, 1.0, 1.0), (15.0, 1.0, -1.0, 1.0), (1.0, 15.0, 1.0, -1.0), (15.0, 15.0, -1.0, -1.0)] {
                k.line(&[(x + dx * 3.0, y), (x, y), (x, y + dy * 3.0)], FG, 1.4);
            }
        }
        "Grids" => {
            for i in 0..4 {
                let v = 2.0 + i as f32 * 4.0;
                k.line(&[(v, 1.0), (v, 15.0)], DIM, 0.9);
                k.line(&[(1.0, v), (15.0, v)], DIM, 0.9);
            }
            k.dot(6.0, 10.0, 1.6, BLUE);
        }
        "Save" => k.floppy(1.5, 1.5, 13.0, BLUE),
        "Shielding Groups" => {
            k.list(1.0, 2.5, 8.0, 3, BLUE);
            k.line(&[(10.0, 8.0), (15.5, 8.0)], COPPER, 1.4);
            for x in [11.0, 14.0] {
                k.via(x, 4.5, 1.1);
                k.via(x, 11.5, 1.1);
            }
        }
        _ => return false,
    }
    true
}

/// Every label this file draws (for the tests and the inventory of the menus).
#[cfg(test)]
pub const LABELS: &[&str] = &[
    "New",
    "Close",
    "Save As",
    "Save Copy As",
    "Import",
    "Export",
    "Run Script",
    "Recent Documents",
    "Recent Projects",
    "Recent Project Groups",
    "Exit",
    "Open Project",
    "Open Project Group",
    "Save Project As",
    "Save Project Group As",
    "Export Project (zip)",
    "Smart PDF",
    "Import Wizard",
    "Output Job",
    "KiCad Project",
    "KiCad Symbol Library",
    "KiCad Footprint Library",
    "KiCad Library",
    "DXF Graphics",
    "DXF Board Outline",
    "Specctra Session (SES)",
    "IDF Board",
    "Altium Project",
    "Altium Library",
    "Gerber X2",
    "Excellon Drill",
    "ODB++",
    "IPC-2581",
    "IPC-D-356 Netlist",
    "Pick and Place",
    "Test Point Report",
    "Netlist (JSON)",
    "Netlist (CSV)",
    "Netlist (SPICE)",
    "Schematic PDF",
    "Board PDF",
    "STEP 3D Model",
    "DXF",
    "IDF",
    "Specctra Design (DSN)",
    "Component Library",
    "Copy As Text",
    "Paste Array",
    "Select All",
    "Deselect All",
    "Delete",
    "Duplicate",
    "Rotate Selection",
    "Align",
    "Left",
    "Right",
    "Top",
    "Bottom",
    "Horizontal Centres",
    "Vertical Centres",
    "Distribute Horizontally",
    "Distribute Vertically",
    "Jump",
    "Location",
    "Component",
    "Net",
    "Pad",
    "Selection Memory",
    "Store",
    "Recall",
    "Clear All",
    "Selected Objects",
    "Fit Document",
    "2D Layout Mode",
    "3D Layout Mode",
    "Assembly View",
    "Panels",
    "Projects",
    "PCB",
    "Properties",
    "Messages",
    "Components",
    "View Configuration",
    "Toggle Units",
    "Cross Probe Next Message",
    "Cross Probe Previous Message",
    "Add New to Project",
    "Remove from Project",
    "Project Documents",
    "Close Project Documents",
    "Close Project",
    "Add Variant",
    "Rename Variant",
    "Remove Variant",
    "Local History",
    "Project Packager",
    "Rename",
    "Explore",
    "Project Library",
    "Shortcut Keys",
    "About",
    "Hierarchy Report",
    "Place Probe",
    "Annotate Schematics Quietly",
    "Reset Schematic Designators",
    "Increment Part Number",
    "Parameter Manager",
    "Update From Libraries",
    "Update Selected From Libraries",
    "Make Schematic Library",
    "Make PCB Library",
    "Signal Integrity",
    "Rules",
    "Rule Wizard",
    "Classes",
    "Create xSignals From Selected Components",
    "Layer Stack Manager",
    "Define Board Size",
    "Redefine Board Shape",
    "Reset to Rectangle",
    "Set Origin",
    "Reset Origin",
    "Board Planning",
    "Place Selected Components",
    "Place Component",
    "Auto Place Selected",
    "Copy Room Format",
    "Reset Error Markers",
    "Browse Violations",
    "Board Information",
    "Net Lengths",
    "Differential Pairs",
    "Test Points",
    "Auto Route All",
    "Auto Route Selected",
    "Route Bus",
    "Fanout Selected Components",
    "BGA Escape Selected Component",
    "Clean Up Tracks",
    "Equalize Net Lengths",
    "Slice Tracks",
    "Un-Route Net",
    "Un-Route Component",
    "Un-Route Connection",
    "Un-Route All",
    "Add Shielding to Net",
    "Stitching Groups",
    "Shielding Groups",
    "Update Schematics",
    "Import Changes",
    "Fit All Objects",
    "Grids",
    "Save",
    "New in PCBCraft",
    "Exploring PCBCraft",
    "Mirror X",
    "Mirror Y",
];

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;
    use eframe::egui::{Context, LayerId, RawInput};
    use std::collections::HashMap;

    /// The shapes `label`'s icon paints, as text (to compare two icons).
    fn drawing(label: &str) -> String {
        let ctx = Context::default();
        let mut out = String::new();
        let _ = ctx.run(RawInput::default(), |ctx| {
            let p = ctx.layer_painter(LayerId::background());
            assert!(paint(&p, Rect::from_min_size(pos2(0.0, 0.0), vec2(16.0, 16.0)), label), "{label} has no icon");
            out = ctx.graphics(|g| {
                format!(
                    "{:?}",
                    g.get(LayerId::background())
                        .map(|l| l.all_entries().map(|s| format!("{s:?}")).collect::<Vec<_>>())
                )
            });
        });
        out
    }

    #[test]
    fn every_label_has_its_own_picture() {
        let mut seen: HashMap<String, &str> = HashMap::new();
        for l in LABELS {
            if let Some(other) = seen.insert(drawing(l), l) {
                panic!("{l} and {other} have the same icon");
            }
        }
    }

    #[test]
    fn the_trailing_dots_do_not_count_and_unknown_labels_have_none() {
        assert!(has("Rules...") && has("Rules"));
        assert!(!has("No Such Command"));
        assert!(has("Update Schematics in DemoBoard.PrjPcb") && has("Import Changes From DemoBoard.PrjPcb"));
        assert_eq!(drawing("Update PCB Document"), drawing("Import Changes"), "the same update");
        assert!(!has("Undo Move"), "Undo keeps its own icon");
    }
}
