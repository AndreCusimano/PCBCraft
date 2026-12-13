//! Title block of a schematic sheet: the project's `SheetTemplate` drawn with the values of
//! one sheet. One list of primitives (`prims`) serves the sheet editor (`draw`), the template editor's
//! canvas and the prints (`output::plot_sheet`), so all of them show the same block.
//!
//! Coordinates of a template are sheet units (10 mil) from the block's origin corner (`SheetTemplate::origin`),
//! x and y positive into the block. The block itself sits in the sheet's corner `sheet_corner`, inside the
//! inner rectangle of the border (`Inner`). `page_of` turns a template point into page coordinates (x right,
//! y down). A text is anchored at its top-left corner (or its top-centre or top-right, by `TbAlign`).
//!
//! `=Name` and `[Name]` in a text both name a parameter (`project::params`). The specials are `=Title` (the project's
//! Title when set, else the document name), `=DocumentName`, `=SheetNumber`, `=SheetTotal` (sheets of the project),
//! `=Date` / `=CurrentDate` (today), `=CurrentTime`, `=ProjectName`, `=Version` and `=Variant`.
//! Other names are the sheet's parameters (`Sheet::params`, where "*" means unset), then the template's
//! then the project's parameters (Project Options > Parameters), then the template's default
//! parameters; a name found nowhere resolves to the empty text.

use crate::model::page::{self, PageOverrides};
use crate::model::{paper_mm, Border, DocKind, Document, Project, Sheet, SheetTemplate, TbAlign, TbAnchor, TbVAlign, Workspace};
use emath::{Pos2, Rect};
use std::collections::BTreeMap;

/// The inner rectangle of a border (the work area), page coordinates (min, max) in sheet units.
pub type Inner = ([f32; 2], [f32; 2]);

/// Values of the special parameters for one sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TbValues {
    /// Name of the document (`=Title`).
    pub title: String,
    pub sheet_number: usize,
    pub sheet_total: usize,
    pub date: String,
    /// The time of day (`[CurrentTime]`), hh:mm.
    pub time: String,
    pub project_name: String,
    pub version: String,
    pub variant: String,
    /// The project's parameters: `=Name` after the sheet's own.
    pub project_params: BTreeMap<String, String>,
}

/// The template a sheet draws its block from, with the parameters and special values of that sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct TbSource {
    /// The template's geometry in sheet units: scaled by `k` for a sheet of another U (`of_template`).
    pub tpl: SheetTemplate,
    /// The sheet's own parameters (`Sheet::params`).
    pub params: BTreeMap<String, String>,
    pub values: TbValues,
    /// Factor from the template's geometry to sheet units (`model::tpl_scale`); 1 for the template itself.
    pub k: f32,
    /// The frame of the block in sheet units (scaled by `k`).
    pub border: Border,
    /// False when the sheet hides its title block (`PageOverrides::show_title_block`): the block is then neither
    /// drawn, printed nor picked. The frame stays.
    pub shown: bool,
}

impl TbSource {
    /// A source whose geometry is used as it is (k = 1): the template editor's own canvas and the tests.
    pub fn new(tpl: SheetTemplate, params: BTreeMap<String, String>, values: TbValues) -> TbSource {
        let border = tpl.border();
        TbSource {
            tpl,
            params,
            values,
            k: 1.0,
            border,
            shown: true,
        }
    }

    /// A source for a sheet whose U is the template's `unit_mm`: the geometry and the frame are scaled so
    /// that the block keeps its size on paper while the sheet's content grows or shrinks with U.
    pub fn of_template(tpl: SheetTemplate, params: BTreeMap<String, String>, values: TbValues) -> TbSource {
        let k = crate::model::tpl_scale(tpl.unit_mm);
        let b = tpl.border();
        let border = Border {
            outer: b.outer * k,
            inner: b.inner * k,
            ..b
        };
        TbSource {
            tpl: tpl.scaled(k),
            params,
            values,
            k,
            border,
            shown: true,
        }
    }
}

/// One drawn piece of a block, in page coordinates (sheet units, y down). Widths are in sheet units;
/// 0 = the thin line.
#[derive(Clone, Debug, PartialEq)]
pub enum TbPrim {
    Line {
        a: [f32; 2],
        b: [f32; 2],
        width: f32,
    },
    /// An arc, curve or rectangle as a polyline (`closed` for a rectangle).
    Poly {
        pts: Vec<[f32; 2]>,
        closed: bool,
        width: f32,
    },
    Circle {
        c: [f32; 2],
        r: f32,
        filled: bool,
        width: f32,
    },
    /// A picture: its box (min, max corners, page coordinates) and its index in `SheetTemplate::images`.
    Image {
        min: [f32; 2],
        max: [f32; 2],
        src: usize,
    },
    /// `pos` is the top-left corner of the text (its top-centre or top-right when aligned); `src` is the
    /// index in `SheetTemplate::texts`.
    Text {
        pos: [f32; 2],
        text: String,
        size: f32,
        bold: bool,
        align: TbAlign,
        valign: TbVAlign,
        src: usize,
    },
}

/// Today's date as the title block shows it (dd/mm/yyyy).
pub fn today() -> String {
    chrono::Local::now().format("%d/%m/%Y").to_string()
}

/// The time of day as the blocks show it (hh:mm).
pub fn now_time() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// Values of the specials for a document named `name`, the `number`-th of `total` sheets of `project`.
pub fn values_of(project: &Project, name: &str, number: usize, total: usize) -> TbValues {
    TbValues {
        title: name.to_string(),
        sheet_number: number,
        sheet_total: total,
        date: today(),
        time: now_time(),
        project_name: project.name.clone(),
        version: project.version.to_string(),
        variant: project.variants.get(project.current_variant).cloned().unwrap_or_default(),
        project_params: project.options.parameters.as_map(),
    }
}

/// The page overrides of sheet `doc` (`Sheet::page`); none for a document that is not a sheet.
pub fn sheet_overrides(project: &Project, doc: u64) -> PageOverrides {
    match project.docs.iter().find(|d| d.id == doc).map(|d| &d.kind) {
        Some(DocKind::Sheet(s)) => s.page.clone(),
        _ => PageOverrides::default(),
    }
}

/// The `SheetTemplate` document `tid` of `project`, if there is one.
pub fn template_doc(project: &Project, tid: u64) -> Option<SheetTemplate> {
    project.docs.iter().find(|d| d.id == tid).and_then(|d| match &d.kind {
        DocKind::SheetTemplate(t) => Some((**t).clone()),
        _ => None,
    })
}

/// The template document sheet `doc` draws from: its own `Sheet::template` when that is a template of the
/// project, else the project's template (`Project::sheet_template`). None when neither exists.
pub fn template_id_of(project: &Project, doc: u64) -> Option<u64> {
    let own = match project.docs.iter().find(|d| d.id == doc).map(|d| &d.kind) {
        Some(DocKind::Sheet(s)) => s.template,
        _ => None,
    };
    own.filter(|t| template_doc(project, *t).is_some())
        .or(project.sheet_template)
        .filter(|t| template_doc(project, *t).is_some())
}

/// The template sheet `doc` works with (see `template_id_of`); the built-in default when it has none.
pub fn template_for(project: &Project, doc: u64) -> SheetTemplate {
    template_id_of(project, doc).and_then(|tid| template_doc(project, tid)).unwrap_or_default()
}

/// The page settings sheet `doc` works with: its overrides on its template (see `template_for`, `model::page`).
pub fn page_template(project: &Project, doc: u64) -> SheetTemplate {
    page::apply(&template_for(project, doc), &sheet_overrides(project, doc))
}

/// The colour of the sheet border (frame lines and zone marks) of a sheet: the template's colour with the
/// sheet's override, else black. `tb` is the sheet's block source when it draws one (its template is already
/// applied to it).
pub fn border_rgb(tb: Option<&TbSource>, sheet: &Sheet) -> [u8; 3] {
    match tb {
        Some(s) => s.tpl.border_color.unwrap_or(page::DEFAULT_BORDER),
        None => page::border_rgb(&sheet.page, &SheetTemplate::default()),
    }
}

/// The block source for sheet `doc` of `project`: None when the project has no sheet template. The sheet's
/// page overrides are applied to the template first.
pub fn source_in(project: &Project, doc: u64, name: &str) -> Option<TbSource> {
    let tid = template_id_of(project, doc)?;
    let Some(Document {
        kind: DocKind::SheetTemplate(t),
        ..
    }) = project.docs.iter().find(|d| d.id == tid)
    else {
        return None;
    };
    let sheets: Vec<&Document> = project.docs.iter().filter(|d| matches!(d.kind, DocKind::Sheet(_))).collect();
    let number = sheets.iter().position(|d| d.id == doc).map_or(1, |i| i + 1);
    let params = match project.docs.iter().find(|d| d.id == doc).map(|d| &d.kind) {
        Some(DocKind::Sheet(s)) => s.params.clone(),
        _ => BTreeMap::new(),
    };
    let ov = sheet_overrides(project, doc);
    let mut src = TbSource::of_template(page::apply(t, &ov), params, values_of(project, name, number, sheets.len().max(1)));
    src.shown = page::show_title_block(&ov);
    Some(src)
}

/// The block source for document `doc` of the workspace (see `source_in`).
pub fn source_for(ws: &Workspace, doc: u64) -> Option<TbSource> {
    let project = ws.projects.iter().find(|p| p.docs.iter().any(|d| d.id == doc))?;
    let name = project.docs.iter().find(|d| d.id == doc)?.name.clone();
    source_in(project, doc, &name)
}

/// Border of a sheet: the template's frame when the sheet draws a block from one (`tb`), else the built-in
/// frame of the sheet (`builtin_border`).
pub fn border_for(tb: Option<&TbSource>, sheet: &Sheet) -> Border {
    match tb {
        Some(s) => s.border,
        None => builtin_border(sheet.show_zones, [sheet.zones_h, sheet.zones_v], &sheet.page),
    }
}

/// The template a sheet without a project template works with: the built-in block. Its frame follows the
/// sheet's own zone fields (`show_zones`, `zones`); everything else is `SheetTemplate::default()`
/// (top-left grid origin, bottom-right block corner, block shown).
pub fn builtin_base(show_zones: bool, zones: [u32; 2]) -> SheetTemplate {
    SheetTemplate {
        show_zones,
        zones_h: zones[0],
        zones_v: zones[1],
        ..SheetTemplate::default()
    }
}

/// The border of a sheet without a template: `Border::of_sheet` unless the sheet overrides its frame or margin,
/// then the frame the overrides name on the built-in base. The zone counts are always the sheet's own.
pub fn builtin_border(show_zones: bool, zones: [u32; 2], ov: &PageOverrides) -> Border {
    let frame_only = PageOverrides {
        frame: ov.frame,
        margin: ov.margin,
        ..PageOverrides::default()
    };
    if frame_only.is_empty() {
        return Border::of_sheet(show_zones, zones);
    }
    page::apply(&builtin_base(show_zones, zones), &frame_only).border()
}

/// The box (min, max, page coordinates) of the built-in title block in corner `corner` of `inner`: 400 x 150
/// units, the block the sheets without a template have always drawn (bottom right by default).
pub fn builtin_block_rect(corner: TbAnchor, inner: Inner) -> ([f32; 2], [f32; 2]) {
    let (min, max) = inner;
    let (w, h) = (400.0, 150.0);
    let (x0, x1) = if corner.left() { (min[0], min[0] + w) } else { (max[0] - w, max[0]) };
    let (y0, y1) = if corner.top() { (min[1], min[1] + h) } else { (max[1] - h, max[1]) };
    ([x0, y0], [x1, y1])
}

/// The inner rectangle (work area) of a paper of `paper_units` size with border `b`, page coordinates.
pub fn inner_rect(paper_units: [f32; 2], b: &Border) -> Inner {
    ([b.inner, b.inner], [paper_units[0] - b.inner, paper_units[1] - b.inner])
}

/// Paper size in sheet units for the paper named `paper`.
pub fn paper_units(paper: &str) -> [f32; 2] {
    let (w, h) = paper_mm(paper);
    [w / super::UNIT_MM, h / super::UNIT_MM]
}

/// The grid lines of a schematic (shared by the sheet and the template editor): lines `origin + n * step`
/// in both directions, kept inside `area` and inside `paper` (the sheet's rectangle, so no line leaves the
/// sheet). Units are those of the arguments. Returns the x of the vertical lines and the y of the horizontal
/// lines, ascending. Empty for a step of 0 or less or an empty area.
pub fn grid_lines(paper: Rect, origin: Pos2, step: f32, area: Rect) -> (Vec<f32>, Vec<f32>) {
    let r = area.intersect(paper);
    if step.is_nan() || step <= 0.0 || !r.is_positive() {
        return (vec![], vec![]);
    }
    // Each line is computed from the origin (no sum of steps), so the lines stay exactly on the grid.
    let run = |lo: f32, hi: f32, o: f32| {
        let mut out = vec![];
        let mut n = ((lo - o) / step).ceil();
        loop {
            let v = o + n * step;
            if v > hi {
                break;
            }
            out.push(v);
            n += 1.0;
        }
        out
    };
    (run(r.min.x, r.max.x, origin.x), run(r.min.y, r.max.y, origin.y))
}

/// A template point (from the origin corner `origin` of the block `block`, sheet units) as a page point.
pub fn page_of(origin: TbAnchor, block: Inner, p: [f32; 2]) -> [f32; 2] {
    let (min, max) = block;
    [
        if origin.left() { min[0] + p[0] } else { max[0] - p[0] },
        if origin.top() { min[1] + p[1] } else { max[1] - p[1] },
    ]
}

/// The inverse of `page_of`: a page point as a template point.
pub fn tpl_of(origin: TbAnchor, block: Inner, q: [f32; 2]) -> [f32; 2] {
    let (min, max) = block;
    [
        if origin.left() { q[0] - min[0] } else { max[0] - q[0] },
        if origin.top() { q[1] - min[1] } else { max[1] - q[1] },
    ]
}

/// The zone marks of a frame (sheet units): the dividing lines between zones and the labels (numbers along
/// the top and bottom, letters down the sides, A at the top). None when the frame has no zones.
pub struct ZoneMarks {
    pub lines: Vec<([f32; 2], [f32; 2])>,
    pub labels: Vec<([f32; 2], String)>,
}

/// The zone marks of border `b` on a paper of `paper` sheet units (see `ZoneMarks`).
pub fn zone_marks(b: &Border, paper: [f32; 2]) -> Option<ZoneMarks> {
    let [cols, rows] = b.zones?;
    let (cols, rows) = (cols.max(1), rows.max(1));
    let (outer, inner) = ([b.outer, b.outer], [b.inner, b.inner]);
    let inner_max = [paper[0] - b.inner, paper[1] - b.inner];
    let outer_max = [paper[0] - b.outer, paper[1] - b.outer];
    let (mut lines, mut labels) = (vec![], vec![]);
    let cw = (inner_max[0] - inner[0]) / cols as f32;
    for i in 0..cols {
        let x0 = inner[0] + cw * i as f32;
        if i > 0 {
            lines.push(([x0, outer[1]], [x0, inner[1]]));
            lines.push(([x0, inner_max[1]], [x0, outer_max[1]]));
        }
        let num = (i + 1).to_string();
        let x = x0 + cw / 2.0;
        labels.push(([x, (outer[1] + inner[1]) / 2.0], num.clone()));
        labels.push(([x, (outer_max[1] + inner_max[1]) / 2.0], num));
    }
    let rh = (inner_max[1] - inner[1]) / rows as f32;
    for i in 0..rows {
        let y0 = inner[1] + rh * i as f32;
        if i > 0 {
            lines.push(([outer[0], y0], [inner[0], y0]));
            lines.push(([inner_max[0], y0], [outer_max[0], y0]));
        }
        let letter = ((b'A' + (i % 26) as u8) as char).to_string();
        let y = y0 + rh / 2.0;
        labels.push(([(outer[0] + inner[0]) / 2.0, y], letter.clone()));
        labels.push(([(outer_max[0] + inner_max[0]) / 2.0, y], letter));
    }
    Some(ZoneMarks { lines, labels })
}

impl TbSource {
    /// The names the block can use (see `project::params`).
    pub fn scope(&self) -> crate::project::params::ParamScope {
        crate::project::params::scope_of(&self.values, &self.params, &self.tpl.params)
    }
}

/// The text of a block text: `[Name]` is expanded (`project::params::expand`), then every `=Name` (a `=`
/// followed by letters, digits or `_`) is replaced by its value. A lone `=` stays as it is.
pub fn resolve(text: &str, src: &TbSource) -> String {
    let scope = src.scope();
    let text = crate::project::params::expand(text, &scope);
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '=' {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > i + 1 {
                let name: String = chars[i + 1..j].iter().collect();
                out.push_str(scope.get(&name).unwrap_or(""));
                i = j;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// The block as primitives, in page coordinates, for the inner rectangle `inner` of the border.
pub fn prims(src: &TbSource, inner: Inner) -> Vec<TbPrim> {
    if !src.shown {
        return vec![];
    }
    let block = block_rect(src, inner);
    let o = src.tpl.origin();
    let to = |p: [f32; 2]| page_of(o, block, p);
    let mut out: Vec<TbPrim> = src
        .tpl
        .lines
        .iter()
        .map(|l| TbPrim::Line {
            a: to(l.a),
            b: to(l.b),
            width: l.width,
        })
        .collect();
    for arc in &src.tpl.arcs {
        out.push(TbPrim::Poly {
            pts: arc.points().into_iter().map(to).collect(),
            closed: false,
            width: arc.width,
        });
    }
    for c in &src.tpl.curves {
        out.push(TbPrim::Poly {
            pts: c.points().into_iter().map(to).collect(),
            closed: false,
            width: c.width,
        });
    }
    for r in &src.tpl.rects {
        out.push(TbPrim::Poly {
            pts: r.points().into_iter().map(to).collect(),
            closed: true,
            width: r.width,
        });
    }
    for c in &src.tpl.circles {
        out.push(TbPrim::Circle {
            c: to(c.center),
            r: c.r,
            filled: c.filled,
            width: c.width,
        });
    }
    for (i, im) in src.tpl.images.iter().enumerate() {
        // The box between its two corners, whichever way the anchor mirrors it.
        let (p, q) = (to([im.x, im.y]), to([im.x + im.w, im.y + im.h]));
        out.push(TbPrim::Image {
            min: [p[0].min(q[0]), p[1].min(q[1])],
            max: [p[0].max(q[0]), p[1].max(q[1])],
            src: i,
        });
    }
    for (i, t) in src.tpl.texts.iter().enumerate() {
        out.push(TbPrim::Text {
            pos: to([t.x, t.y]),
            text: resolve(&t.text, src),
            size: t.size,
            bold: t.bold,
            align: t.align,
            valign: t.valign,
            src: i,
        });
    }
    out
}

/// The box of the block (min, max) in page coordinates: it sits in the sheet corner `sheet_corner` of `inner`.
pub fn block_rect(src: &TbSource, inner: Inner) -> ([f32; 2], [f32; 2]) {
    let (min, max) = inner;
    let (w, h) = (src.tpl.size[0], src.tpl.size[1]);
    let a = src.tpl.sheet_corner;
    let x0 = if a.left() { min[0] } else { max[0] - w };
    let y0 = if a.top() { min[1] } else { max[1] - h };
    ([x0, y0], [x0 + w, y0 + h])
}

/// Left edge of a text box of width `w` whose origin is at `x`, for the horizontal alignment `align`.
pub fn text_x0(align: TbAlign, x: f32, w: f32) -> f32 {
    match align {
        TbAlign::Left => x,
        TbAlign::Center => x - w / 2.0,
        TbAlign::Right => x - w,
    }
}

/// Top edge of a text box of height `h` whose origin is at `y`, for the vertical alignment `valign`.
pub fn text_y0(valign: TbVAlign, y: f32, h: f32) -> f32 {
    match valign {
        TbVAlign::Top => y,
        TbVAlign::Middle => y - h / 2.0,
        TbVAlign::Bottom => y - h,
    }
}

/// Rough box of text `i` of the block (x0, y0, x1, y1) in page coordinates, from its resolved length.
/// Used to pick a text with the pointer and to outline the selected one.
pub fn text_box(src: &TbSource, inner: Inner, i: usize) -> Option<[f32; 4]> {
    prims(src, inner).into_iter().find_map(|p| match p {
        TbPrim::Text {
            pos,
            text,
            size,
            align,
            valign,
            src: s,
            ..
        } if s == i => {
            let w = (text.chars().count() as f32 * size * 0.6).max(size * 0.5);
            let x0 = text_x0(align, pos[0], w);
            let y0 = text_y0(valign, pos[1], size);
            Some([x0, y0, x0 + w, y0 + size])
        }
        _ => None,
    })
}
