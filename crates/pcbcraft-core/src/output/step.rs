//! STEP export: the board assembly as an ISO 10303-21 file (AP214 structure), written from
//! the public description of the Part 21 syntax and the AP214 entities. Units are millimetres.
//!
//! Product structure:
//! - The board is the root PRODUCT (named after the document). Its shape representation holds the
//!   board solid, copper and mask slabs as coloured bodies.
//! - Each distinct footprint definition is a PRODUCT with one shape representation holding its
//!   geometry in the footprint-local frame, once. That representation is wrapped in a
//!   REPRESENTATION_MAP, so instances reuse it.
//! - Each placed footprint is a PRODUCT named by its designator, whose shape representation is a
//!   single MAPPED_ITEM of the definition's map. It hangs under the board with a
//!   NEXT_ASSEMBLY_USAGE_OCCURRENCE (name and reference designator = designator), and the placement
//!   is an ITEM_DEFINED_TRANSFORMATION in a REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION, tied in
//!   with a CONTEXT_DEPENDENT_SHAPE_REPRESENTATION. A placement is a rigid map: footprint bottom
//!   sides are a rotation (x and z flipped), so no reflection is needed.
//! - Geometry: a mesh becomes faces (ADVANCED_FACE on a PLANE, FACE_OUTER_BOUND around a POLY_LOOP of
//!   CARTESIAN_POINTs). Points are shared inside a mesh, and faces on the same plane share one PLANE.
//!   A closed mesh is a CLOSED_SHELL in a FACETED_BREP; otherwise an OPEN_SHELL in a
//!   SHELL_BASED_SURFACE_MODEL. Footprints whose model is a STEP file in millimetres embed that
//!   file's B-rep (see `step_embed`) instead of the mesh.
//! - Colours: STYLED_ITEM -> PRESENTATION_STYLE_ASSIGNMENT -> SURFACE_STYLE_USAGE -> ... ->
//!   COLOUR_RGB on each body, collected in one MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION.
//!   The alpha of the mesh colour is not written. Embedded models keep their own styles.
//! - Degenerate triangles (zero area or bad indices or non-finite positions) are skipped.
//! - Not used: AP242 tessellated geometry (TRIANGULATED_FACE). It needs the AP242 schema, and no
//!   reader on this machine checks it, so the output stays AP214 B-rep.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use super::step_embed::{self, Embed};
use crate::mesh3d::build;
use crate::mesh3d::model_paths::ModelContext;
use crate::mesh3d::Mesh;
use crate::model::{FootprintDef, Pcb};

const SCHEMA: &str = "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }";

/// What to write. The default is the whole assembly with the source models where they load.
#[derive(Clone, Debug)]
pub struct StepOptions {
    /// false = the board only.
    pub components: bool,
    /// Designators left out.
    pub exclude: Vec<String>,
    /// Embed the STEP models of footprints (else their meshes).
    pub models: bool,
    /// The drilled holes of the board (false = the board without holes).
    pub holes: bool,
    /// How model paths resolve (project and library folders, variables).
    pub ctx: ModelContext,
}

impl Default for StepOptions {
    fn default() -> Self {
        StepOptions {
            components: true,
            exclude: vec![],
            models: true,
            holes: true,
            ctx: ModelContext::default(),
        }
    }
}

/// What the file holds, for the caller.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepReport {
    /// Board bodies with at least one usable triangle.
    pub board_bodies: usize,
    /// Footprint definitions written (one shape representation each).
    pub definitions: usize,
    /// Of those, definitions whose geometry is embedded from a STEP model.
    pub embedded_definitions: usize,
    /// Model references embedded as B-rep.
    pub embedded_models: usize,
    /// Placed footprints (instances).
    pub instances: usize,
    /// Footprints left out: (designator, reason).
    pub skipped: Vec<(String, String)>,
    /// Notes on models that were drawn as meshes or left out.
    pub notes: Vec<String>,
}

/// STEP text of the meshes as one product (no instances), with the current UTC time.
pub fn write_meshes(meshes: &[Mesh], name: &str) -> String {
    write_meshes_at(meshes, name, &iso_now())
}

/// STEP text of the meshes with a given header time (ISO 8601, e.g. `2026-11-10T12:00:00`).
pub fn write_meshes_at(meshes: &[Mesh], name: &str, stamp: &str) -> String {
    let mut w = Writer::new(name);
    let (_, pds) = w.product(name);
    let sr = w.bodies_rep(name, meshes).unwrap_or_else(|| w.sr_plain(name, &[]));
    w.sdr(pds, sr);
    w.colours_presentation(name);
    w.finish(name, stamp)
}

/// The board assembly with the default options (all parts, source models where they load).
pub fn write(pcb: &Pcb, name: &str) -> String {
    write_with(pcb, name, &StepOptions::default()).0
}

/// The board assembly with options, and what was written.
pub fn write_with(pcb: &Pcb, name: &str, opts: &StepOptions) -> (String, StepReport) {
    write_with_stamp(pcb, name, opts, &iso_now())
}

/// As `write_with`, with a given header time.
pub fn write_with_stamp(pcb: &Pcb, name: &str, opts: &StepOptions, stamp: &str) -> (String, StepReport) {
    let mut w = Writer::new(name);
    let mut report = StepReport::default();
    let th = pcb.stackup.total_thickness().mm64();

    // Board: solid and layers, in the board frame.
    // A board with no shape has no board body (its parts are still written).
    let mut board = if pcb.has_board() { build::board_solid_holes(pcb, opts.holes) } else { vec![] };
    if pcb.has_board() {
        board.extend(build::board_layers_holes(pcb, opts.holes));
    }
    report.board_bodies = board.iter().filter(|m| piece(m).is_some()).count();
    let (board_pd, board_pds) = w.product(name);
    let board_sr = w.bodies_rep(name, &board).unwrap_or_else(|| w.sr_plain(name, &[]));
    w.sdr(board_pds, board_sr);

    if opts.components {
        let mut maps: HashMap<String, Option<usize>> = HashMap::new();
        for fp in &pcb.footprints {
            let designator = fp.designator.trim().to_string();
            let refdes = if designator.is_empty() {
                format!("Footprint {}", fp.uid)
            } else {
                designator.clone()
            };
            if opts.exclude.iter().any(|e| e.trim() == designator) {
                report.skipped.push((refdes, "excluded".into()));
                continue;
            }
            // Parts Do Not Place or Not in BOM in the variant: `ctx.hidden` (see `Project::unmounted_3d_for`).
            if opts.ctx.hidden.contains(&designator) {
                report.skipped.push((refdes, "not mounted in the variant".into()));
                continue;
            }
            let Some(def) = pcb.def_of(fp) else {
                report.skipped.push((refdes, "no footprint definition".into()));
                continue;
            };
            let map = match maps.get(&fp.footprint) {
                Some(m) => *m,
                None => {
                    let m = w.definition(def, &opts.ctx, opts.models, &mut report);
                    maps.insert(fp.footprint.clone(), m);
                    m
                }
            };
            let Some(map) = map else {
                report.skipped.push((refdes, "no geometry".into()));
                continue;
            };
            w.instance(&refdes, board_pd, board_sr, map, build::footprint_placement(fp, th));
            report.instances += 1;
        }
    }
    w.colours_presentation(name);
    (w.finish(name, stamp), report)
}

/// Number of entities in a STEP text written by this module (its `#n=` data lines).
pub fn entity_count(step: &str) -> usize {
    step.lines().filter(|l| l.starts_with('#')).count()
}

// ---------------------------------------------------------------- writer

/// DATA section entities, numbered in the order they are added (line n is `#n`).
#[derive(Default)]
struct Data {
    lines: Vec<String>,
}

impl Data {
    fn add(&mut self, body: String) -> usize {
        self.lines.push(body);
        self.lines.len()
    }

    /// An id to fill later (for entities that refer to ids written after them).
    fn reserve(&mut self) -> usize {
        self.lines.push(String::new());
        self.lines.len()
    }

    fn fill(&mut self, id: usize, body: String) {
        self.lines[id - 1] = body;
    }
}

struct Writer {
    d: Data,
    /// The geometric context (millimetres, radians, steradians).
    ctx: usize,
    /// Product context and product definition context.
    pctx: usize,
    pdc: usize,
    /// Planes shared by faces, by quantised normal and offset.
    planes: HashMap<[i64; 4], usize>,
    /// The identity placement (shared).
    ident: Option<usize>,
    /// Colour styles of the bodies, for the presentation representation.
    styled: Vec<usize>,
}

impl Writer {
    fn new(name: &str) -> Self {
        let mut d = Data::default();
        let unit_len = d.add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )".into());
        let ang = d.add("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )".into());
        let sol = d.add("( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )".into());
        let unc = d.add(format!(
            "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#{unit_len},{},{})",
            text("distance_accuracy_value"),
            text("confusion accuracy")
        ));
        let ctx = d.add(format!(
            "( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT({}) \
             GLOBAL_UNIT_ASSIGNED_CONTEXT({}) REPRESENTATION_CONTEXT('Context3D','3D') )",
            set(&[unc]),
            set(&[unit_len, ang, sol])
        ));
        let app = d.add("APPLICATION_CONTEXT('core data for automotive mechanical design processes')".into());
        d.add(format!(
            "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app})"
        ));
        let pctx = d.add(format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
        let pdc = d.add(format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));
        let _ = name;
        Writer {
            d,
            ctx,
            pctx,
            pdc,
            planes: HashMap::new(),
            ident: None,
            styled: Vec::new(),
        }
    }

    /// A product with its definition and shape: (product definition, product definition shape).
    fn product(&mut self, name: &str) -> (usize, usize) {
        let product = self.d.add(format!("PRODUCT({},{},'',{})", text(name), text(name), set(&[self.pctx])));
        self.d.add(format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,{})", set(&[product])));
        let pdf = self.d.add(format!("PRODUCT_DEFINITION_FORMATION('1','',#{product})"));
        let pd = self.d.add(format!("PRODUCT_DEFINITION('1',$,#{pdf},#{})", self.pdc));
        let pds = self.d.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
        (pd, pds)
    }

    fn sdr(&mut self, pds: usize, sr: usize) {
        self.d.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{sr})"));
    }

    fn sr_plain(&mut self, name: &str, items: &[usize]) -> usize {
        self.d.add(format!("SHAPE_REPRESENTATION({},{},#{})", text(name), set(items), self.ctx))
    }

    fn ident_axis(&mut self) -> usize {
        if let Some(i) = self.ident {
            return i;
        }
        let o = self.d.add("CARTESIAN_POINT('',(0.,0.,0.))".into());
        let z = self.d.add("DIRECTION('',(0.,0.,1.))".into());
        let x = self.d.add("DIRECTION('',(1.,0.,0.))".into());
        let a = self.d.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"));
        self.ident = Some(a);
        a
    }

    /// A placement from an origin and the z and x directions (real64 precision).
    fn axis(&mut self, origin: [f64; 3], z: [f64; 3], x: [f64; 3]) -> usize {
        let o = self.d.add(format!(
            "CARTESIAN_POINT('',({},{},{}))",
            step_embed::real64(origin[0]),
            step_embed::real64(origin[1]),
            step_embed::real64(origin[2])
        ));
        let dz = self.d.add(format!(
            "DIRECTION('',({},{},{}))",
            step_embed::real64(z[0]),
            step_embed::real64(z[1]),
            step_embed::real64(z[2])
        ));
        let dx = self.d.add(format!(
            "DIRECTION('',({},{},{}))",
            step_embed::real64(x[0]),
            step_embed::real64(x[1]),
            step_embed::real64(x[2])
        ));
        self.d.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{dz},#{dx})"))
    }

    fn map(&mut self, origin: usize, sr: usize) -> usize {
        self.d.add(format!("REPRESENTATION_MAP(#{origin},#{sr})"))
    }

    /// The shape representation of a set of mesh bodies; None when no body has a usable triangle.
    fn bodies_rep(&mut self, name: &str, meshes: &[Mesh]) -> Option<usize> {
        let pieces: Vec<(usize, Piece)> = meshes.iter().enumerate().filter_map(|(i, m)| piece(m).map(|p| (i, p))).collect();
        if pieces.is_empty() {
            return None;
        }
        let any_open = pieces.iter().any(|(_, p)| !p.closed);
        let mut items = Vec::new();
        for (i, p) in &pieces {
            let m = &meshes[*i];
            let shell = self.write_shell(m, p);
            let label = text(&format!("Body {}", i + 1));
            let item = if any_open {
                self.d.add(format!("SHELL_BASED_SURFACE_MODEL({label},{})", set(&[shell])))
            } else {
                self.d.add(format!("FACETED_BREP({label},#{shell})"))
            };
            let st = self.colour(m.color, item);
            self.styled.push(st);
            items.push(item);
        }
        Some(if any_open {
            self.d
                .add(format!("MANIFOLD_SURFACE_SHAPE_REPRESENTATION({},{},#{})", text(name), set(&items), self.ctx))
        } else {
            self.d
                .add(format!("FACETED_BREP_SHAPE_REPRESENTATION({},{},#{})", text(name), set(&items), self.ctx))
        })
    }

    /// Faces of one mesh and its shell; returns the shell id. Faces on the same plane share it.
    fn write_shell(&mut self, m: &Mesh, p: &Piece) -> usize {
        let mut verts: HashMap<[u32; 3], usize> = HashMap::new();
        let mut faces = Vec::new();
        for t in &p.tris {
            let q = t.map(|i| to_f64(m.positions[i]));
            let ids = t.map(|i| vertex(&mut self.d, &mut verts, m.positions[i]));
            let e1 = sub(q[1], q[0]);
            let e2 = sub(q[2], q[0]);
            let normal = scale(cross(e1, e2));
            let xdir = scale(e1);
            let key = plane_key(normal, dot(normal, q[0]));
            let plane = match self.planes.get(&key) {
                Some(&pl) => pl,
                None => {
                    let nrm = self.d.add(format!(
                        "DIRECTION('',({},{},{}))",
                        real(normal[0] as f32),
                        real(normal[1] as f32),
                        real(normal[2] as f32)
                    ));
                    let refd = self.d.add(format!(
                        "DIRECTION('',({},{},{}))",
                        real(xdir[0] as f32),
                        real(xdir[1] as f32),
                        real(xdir[2] as f32)
                    ));
                    let place = self.d.add(format!("AXIS2_PLACEMENT_3D('',#{},#{nrm},#{refd})", ids[0]));
                    let pl = self.d.add(format!("PLANE('',#{place})"));
                    self.planes.insert(key, pl);
                    pl
                }
            };
            let lp = self.d.add(format!("POLY_LOOP('',{})", set(&ids)));
            let bound = self.d.add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
            faces.push(self.d.add(format!("ADVANCED_FACE('',{},#{plane},.T.)", set(&[bound]))));
        }
        let kind = if p.closed { "CLOSED_SHELL" } else { "OPEN_SHELL" };
        self.d.add(format!("{kind}('',{})", set(&faces)))
    }

    /// The colour chain for one body item; returns the styled item.
    fn colour(&mut self, rgba: [u8; 4], item: usize) -> usize {
        let c = rgba[..3].iter().map(|&v| real(v as f32 / 255.0)).collect::<Vec<_>>();
        let rgb = self.d.add(format!("COLOUR_RGB('',{},{},{})", c[0], c[1], c[2]));
        let fill = self.d.add(format!("FILL_AREA_STYLE_COLOUR('',#{rgb})"));
        let fas = self.d.add(format!("FILL_AREA_STYLE('',{})", set(&[fill])));
        let sfa = self.d.add(format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
        let side = self.d.add(format!("SURFACE_SIDE_STYLE('',{})", set(&[sfa])));
        let usage = self.d.add(format!("SURFACE_STYLE_USAGE(.BOTH.,#{side})"));
        let psa = self.d.add(format!("PRESENTATION_STYLE_ASSIGNMENT({})", set(&[usage])));
        self.d.add(format!("STYLED_ITEM('',{},#{item})", set(&[psa])))
    }

    /// The presentation of all coloured bodies (written once, at the end).
    fn colours_presentation(&mut self, name: &str) {
        if !self.styled.is_empty() {
            let styled = std::mem::take(&mut self.styled);
            self.d.add(format!(
                "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION({},{},#{})",
                text(name),
                set(&styled),
                self.ctx
            ));
        }
    }

    /// One footprint definition: its geometry once, as a REPRESENTATION_MAP. None when it has none.
    fn definition(&mut self, def: &FootprintDef, ctx: &ModelContext, models: bool, report: &mut StepReport) -> Option<usize> {
        let mut embeds: Option<Vec<Embed>> = None;
        if models && !def.models.is_empty() {
            let all: Result<Vec<Embed>, String> = def.models.iter().map(|mr| step_embed::embed_model(mr, ctx)).collect();
            match all {
                Ok(v) => embeds = Some(v),
                Err(e) => report.notes.push(format!("{}: drawn as meshes ({e})", def.name)),
            }
        }
        let sr = if let Some(list) = embeds {
            let mut items = Vec::new();
            for e in &list {
                items.push(self.embedded_item(e));
            }
            report.embedded_models += list.len();
            report.embedded_definitions += 1;
            self.sr_plain(&def.name, &items)
        } else {
            let (from_models, outcome) = build::footprint_models(def, ctx);
            report.notes.extend(outcome.notes.iter().map(|n| format!("{}: {n}", def.name)));
            let meshes: Vec<Mesh> = if from_models.is_empty() {
                def.bodies.iter().map(build::body_mesh).collect()
            } else {
                from_models
            };
            self.bodies_rep(&def.name, &meshes)?
        };
        report.definitions += 1;
        let (_, pds) = self.product(&def.name);
        self.sdr(pds, sr);
        let origin = self.ident_axis();
        Some(self.map(origin, sr))
    }

    /// A reflected model's B-rep, written with new ids, as a MAPPED_ITEM placing it.
    fn embedded_item(&mut self, e: &Embed) -> usize {
        let ids: HashMap<u64, usize> = e.ents.keys().map(|k| (*k, self.d.reserve())).collect();
        let lookup = |r: u64| *ids.get(&r).expect("embedded references are reachable");
        for (old, ent) in &e.ents {
            let body = step_embed::ser_ent(ent, &lookup);
            self.d.fill(ids[old], body);
        }
        let solids: Vec<usize> = e.roots.iter().map(|r| ids[r]).collect();
        let model_sr = self.sr_plain("Model", &solids);
        let origin = self.ident_axis();
        let map = self.map(origin, model_sr);
        let col = |j: usize| [e.rot[0][j], e.rot[1][j], e.rot[2][j]];
        let target = self.axis(e.origin, col(2), col(0));
        self.d.add(format!("MAPPED_ITEM('',#{map},#{target})"))
    }

    /// An instance of a definition: its product, the occurrence under the board, and the placement.
    fn instance(&mut self, refdes: &str, parent_pd: usize, parent_sr: usize, map: usize, place: ([f64; 3], [[f64; 3]; 3])) {
        let (pd, pds) = self.product(refdes);
        let ident = self.ident_axis();
        let item = self.d.add(format!("MAPPED_ITEM('',#{map},#{ident})"));
        let sr = self.d.add(format!("SHAPE_REPRESENTATION({},{},#{})", text(refdes), set(&[item]), self.ctx));
        self.sdr(pds, sr);
        let r = text(refdes);
        let nauo = self.d.add(format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE({r},{r},'',#{parent_pd},#{pd},{r})"));
        let occ = self.d.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{nauo})"));
        let (origin, cols) = place;
        let col = |j: usize| [cols[0][j], cols[1][j], cols[2][j]];
        let target = self.axis(origin, col(2), col(0));
        let idt = self.d.add(format!("ITEM_DEFINED_TRANSFORMATION('','',#{ident},#{target})"));
        let rel = format!(
            "(REPRESENTATION_RELATIONSHIP('','',#{sr},#{parent_sr}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{idt}) SHAPE_REPRESENTATION_RELATIONSHIP())"
        );
        let rel = self.d.add(rel);
        self.d.add(format!("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{rel},#{occ})"));
    }

    fn finish(self, name: &str, stamp: &str) -> String {
        let mut out = String::new();
        out.push_str("ISO-10303-21;\nHEADER;\n");
        out.push_str("FILE_DESCRIPTION(('PCBCraft assembly, B-rep definitions and instances'),'2;1');\n");
        let _ = writeln!(out, "FILE_NAME({},{},(''),(''),'PCBCraft','PCBCraft','');", text(name), text(stamp));
        let _ = writeln!(out, "FILE_SCHEMA(('{SCHEMA}'));");
        out.push_str("ENDSEC;\nDATA;\n");
        for (n, line) in self.d.lines.iter().enumerate() {
            let _ = writeln!(out, "#{}={};", n + 1, line);
        }
        out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        out
    }
}

// ---------------------------------------------------------------- mesh helpers

/// The usable triangles of a mesh (indices into `positions`) and whether they form a closed shell.
struct Piece {
    tris: Vec<[usize; 3]>,
    closed: bool,
}

fn key(p: [f32; 3]) -> [u32; 3] {
    p.map(|v| (v + 0.0).to_bits()) // + 0.0 turns -0.0 into 0.0
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn scale(a: [f64; 3]) -> [f64; 3] {
    let l = len(a);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn to_f64(p: [f32; 3]) -> [f64; 3] {
    [p[0] as f64, p[1] as f64, p[2] as f64]
}

/// Plane key: normal to 1e-6 and offset to 1e-4 mm. Faces that agree in both share one PLANE.
fn plane_key(n: [f64; 3], d: f64) -> [i64; 4] {
    [
        (n[0] * 1e6).round() as i64,
        (n[1] * 1e6).round() as i64,
        (n[2] * 1e6).round() as i64,
        (d * 1e4).round() as i64,
    ]
}

/// Usable triangles and closedness of a mesh; `None` when no triangle is usable.
fn piece(m: &Mesh) -> Option<Piece> {
    let mut tris = Vec::new();
    for t in m.indices.chunks(3).filter(|t| t.len() == 3) {
        let idx = [t[0] as usize, t[1] as usize, t[2] as usize];
        let Some(p) = idx.iter().map(|&i| m.positions.get(i).copied()).collect::<Option<Vec<_>>>() else {
            continue;
        };
        if p.iter().any(|q| q.iter().any(|v| !v.is_finite())) {
            continue;
        }
        let (a, b, c) = (to_f64(p[0]), to_f64(p[1]), to_f64(p[2]));
        if len(cross(sub(b, a), sub(c, a))) < 1e-12 {
            continue;
        }
        tris.push(idx);
    }
    if tris.is_empty() {
        return None;
    }
    // Closed: every directed edge occurs once and its reverse occurs once.
    let mut edges: HashMap<([u32; 3], [u32; 3]), u32> = HashMap::new();
    for t in &tris {
        let k = t.map(|i| key(m.positions[i]));
        for e in 0..3 {
            *edges.entry((k[e], k[(e + 1) % 3])).or_insert(0) += 1;
        }
    }
    let closed = edges.iter().all(|(&(a, b), &n)| n == 1 && edges.get(&(b, a)) == Some(&1));
    Some(Piece { tris, closed })
}

/// A cartesian point, shared by all faces of one mesh that use the same position.
fn vertex(d: &mut Data, cache: &mut HashMap<[u32; 3], usize>, p: [f32; 3]) -> usize {
    if let Some(&id) = cache.get(&key(p)) {
        return id;
    }
    let id = d.add(format!("CARTESIAN_POINT('',({},{},{}))", real(p[0]), real(p[1]), real(p[2])));
    cache.insert(key(p), id);
    id
}

/// A set of entity references: `(#1,#2)`.
fn set(ids: &[usize]) -> String {
    let v: Vec<String> = ids.iter().map(|i| format!("#{i}")).collect();
    format!("({})", v.join(","))
}

/// A quoted Part 21 string. Quotes are doubled; characters outside printable ASCII (and the
/// backslash, which is an escape character in Part 21) become spaces.
fn text(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' => out.push(' '),
            ' '..='~' => out.push(c),
            _ => out.push(' '),
        }
    }
    out.push('\'');
    out
}

/// A Part 21 real: always with a decimal point (`1.`, `0.25`, `-3.5E-4`). Takes f32 so the digits
/// are the shortest that read back to the same single-precision value.
fn real(v: f32) -> String {
    let v = if v.is_finite() { v + 0.0 } else { 0.0 };
    if v == 0.0 {
        return "0.".into();
    }
    let a = v.abs();
    if (1e-3..1e7).contains(&a) {
        let s = format!("{v}");
        if s.contains('.') {
            s
        } else {
            s + "."
        }
    } else {
        let s = format!("{v:E}");
        match s.split_once('E') {
            Some((m, e)) if !m.contains('.') => format!("{m}.E{e}"),
            _ => s,
        }
    }
}

/// The current UTC time as ISO 8601 (`YYYY-MM-DDThh:mm:ss`).
fn iso_now() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil date from day count (proleptic Gregorian, days since 1970-01-01).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    /// What the test parser found in a STEP text.
    struct Parsed {
        /// Entity ids defined in the DATA section, in order.
        defined: HashSet<usize>,
        /// Entity names per entity id, in file order.
        names: Vec<(usize, Vec<String>)>,
        /// Bodies of the entities, without the `#n=` prefix, by id.
        bodies: HashMap<usize, String>,
    }

    /// Scans one entity body: references outside quoted strings, and the names of the
    /// parameterised entities (words directly followed by `(`).
    fn scan(body: &str) -> (Vec<usize>, Vec<String>) {
        let b = body.as_bytes();
        let (mut refs, mut names) = (Vec::new(), Vec::new());
        let mut in_str = false;
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if in_str {
                in_str = c != b'\'';
                i += 1;
                continue;
            }
            if c == b'\'' {
                in_str = true;
                i += 1;
            } else if c == b'#' {
                let s = i + 1;
                let mut j = s;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                refs.push(body[s..j].parse().expect("reference number"));
                i = j;
            } else if c.is_ascii_alphabetic() || c == b'_' {
                let s = i;
                let mut j = s;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                if j < b.len() && b[j] == b'(' {
                    names.push(body[s..j].to_string());
                }
                i = j;
            } else {
                i += 1;
            }
        }
        (refs, names)
    }

    /// Part 21 check: header and footer, one entity per line numbered 1..n, every reference to a
    /// defined entity, uppercase entity names, cartesian points with three real coordinates.
    /// Returns the defined ids and every (referencing id, referenced id) pair.
    fn parse(text: &str) -> Parsed {
        assert!(text.starts_with("ISO-10303-21;\nHEADER;\n"), "file must start with the Part 21 header");
        assert!(text.ends_with("ENDSEC;\nEND-ISO-10303-21;\n"), "file must end with ENDSEC and the end tag");
        let header: Vec<&str> = text.lines().take_while(|l| *l != "DATA;").collect();
        assert!(header.iter().any(|l| l.starts_with("FILE_DESCRIPTION(")));
        assert!(header.iter().any(|l| l.starts_with("FILE_NAME(")));
        assert!(header.contains(&"FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));"));
        assert!(header.contains(&"ENDSEC;"), "header section must end");

        let data: Vec<&str> = text.lines().skip_while(|l| *l != "DATA;").skip(1).take_while(|l| *l != "ENDSEC;").collect();
        let mut p = Parsed {
            defined: HashSet::new(),
            names: Vec::new(),
            bodies: HashMap::new(),
        };
        let mut refs_all: Vec<(usize, usize)> = Vec::new();
        for (n, line) in data.iter().enumerate() {
            let rest = line.strip_prefix('#').expect("data line starts with #");
            let (num, body) = rest.split_once('=').expect("data line has '='");
            let id: usize = num.parse().expect("entity number");
            assert_eq!(id, n + 1, "entities are numbered in order");
            let body = body.strip_suffix(';').expect("entity line ends with ';'");
            assert!(!body.is_empty(), "entity #{id} is empty");
            p.defined.insert(id);
            let (refs, names) = scan(body);
            for r in refs {
                refs_all.push((id, r));
            }
            for name in &names {
                assert_eq!(name, &name.to_ascii_uppercase(), "entity name must be uppercase: {name}");
            }
            if let Some(args) = body.strip_prefix("CARTESIAN_POINT('',(").and_then(|s| s.strip_suffix("))")) {
                let coords: Vec<&str> = args.split(',').collect();
                assert_eq!(coords.len(), 3, "cartesian point needs 3 coordinates: {body}");
                for c in coords {
                    assert!(c.contains('.'), "real without decimal point: {c}");
                    c.parse::<f64>().unwrap_or_else(|_| panic!("bad real {c}"));
                }
            }
            p.names.push((id, names));
            p.bodies.insert(id, body.to_string());
        }
        for (from, r) in &refs_all {
            assert!(p.defined.contains(r), "entity #{from} references undefined #{r}");
        }
        p
    }

    fn count(p: &Parsed, name: &str) -> usize {
        p.names.iter().flat_map(|(_, n)| n.iter()).filter(|n| n.as_str() == name).count()
    }

    fn triangles_in(meshes: &[Mesh]) -> usize {
        meshes.iter().filter_map(piece).map(|p| p.tris.len()).sum()
    }

    /// Unit cube, every triangle wound counter-clockwise seen from outside.
    fn cube() -> Mesh {
        let p: Vec<[f32; 3]> = vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [1., 0., 1.],
            [1., 1., 1.],
            [0., 1., 1.],
        ];
        let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
        let mut indices = Vec::new();
        for q in quads {
            for mut t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                let (a, b, c) = (p[t[0]], p[t[1]], p[t[2]]);
                let n = cross(sub(to_f64(b), to_f64(a)), sub(to_f64(c), to_f64(a)));
                let centre = [
                    0.5 - (a[0] + b[0] + c[0]) as f64 / 3.0,
                    0.5 - (a[1] + b[1] + c[1]) as f64 / 3.0,
                    0.5 - (a[2] + b[2] + c[2]) as f64 / 3.0,
                ];
                if dot(n, centre) > 0.0 {
                    t.swap(1, 2); // normal points towards the centre: flip
                }
                indices.extend(t.iter().map(|&i| i as u32));
            }
        }
        Mesh {
            positions: p.clone(),
            normals: vec![[0.0; 3]; 8],
            indices,
            color: [200, 100, 50, 255],
        }
    }

    #[test]
    fn real_numbers_have_a_decimal_point_and_exponent_form() {
        assert_eq!(real(1.0), "1.");
        assert_eq!(real(0.25), "0.25");
        assert_eq!(real(-3.5e-4), "-3.5E-4");
        assert_eq!(real(1e-5), "1.E-5");
        assert_eq!(real(0.0), "0.");
        assert_eq!(real(-0.0), "0.");
        assert_eq!(real(12.5), "12.5");
        assert_eq!(real(2.0e7), "2.E7");
    }

    #[test]
    fn strings_double_their_quotes() {
        assert_eq!(text("it's"), "'it''s'");
        assert_eq!(text("a\\b"), "'a b'");
    }

    #[test]
    fn closed_cube_is_a_faceted_brep_with_a_closed_shell() {
        let meshes = vec![cube()];
        let step = write_meshes_at(&meshes, "Cube", "2026-11-10T12:00:00");
        let p = parse(&step);
        assert_eq!(count(&p, "FACETED_BREP"), 1);
        assert_eq!(count(&p, "CLOSED_SHELL"), 1);
        assert_eq!(count(&p, "OPEN_SHELL"), 0);
        assert_eq!(count(&p, "ADVANCED_FACE"), 12);
        assert_eq!(count(&p, "POLY_LOOP"), 12, "one loop per triangle");
        assert_eq!(count(&p, "CARTESIAN_POINT"), 8, "points are shared inside the mesh");
        assert_eq!(count(&p, "PLANE"), 6, "the two triangles of a quad share their plane");
        assert_eq!(count(&p, "FACETED_BREP_SHAPE_REPRESENTATION"), 1);
        assert_eq!(count(&p, "STYLED_ITEM"), 1);
        assert_eq!(count(&p, "COLOUR_RGB"), 1);
        assert!(step.contains("LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.)"));
        assert!(step.contains("FILE_NAME('Cube','2026-11-10T12:00:00'"));
    }

    #[test]
    fn single_triangle_is_an_open_shell_surface_model() {
        let m = Mesh {
            positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            normals: vec![[0., 0., 1.]; 3],
            indices: vec![0, 1, 2],
            color: [0, 0, 0, 255],
        };
        let step = write_meshes_at(&[m], "Tri", "2026-11-10T12:00:00");
        let p = parse(&step);
        assert_eq!(count(&p, "OPEN_SHELL"), 1);
        assert_eq!(count(&p, "SHELL_BASED_SURFACE_MODEL"), 1);
        assert_eq!(count(&p, "MANIFOLD_SURFACE_SHAPE_REPRESENTATION"), 1);
        assert_eq!(count(&p, "FACETED_BREP"), 0);
        assert_eq!(count(&p, "POLY_LOOP"), 1);
    }

    #[test]
    fn degenerate_and_bad_triangles_are_skipped() {
        let m = Mesh {
            positions: vec![[0., 0., 0.], [1., 0., 0.], [2., 0., 0.], [f32::NAN, 0., 0.]],
            normals: vec![[0., 0., 1.]; 4],
            indices: vec![0, 1, 2, 0, 1, 9, 0, 1, 3],
            color: [0, 0, 0, 255],
        };
        assert!(piece(&m).is_none());
        let step = write_meshes_at(&[m], "Bad", "2026-11-10T12:00:00");
        let p = parse(&step);
        assert_eq!(count(&p, "POLY_LOOP"), 0);
    }

    /// The demo board with the default options, and the parse of its text.
    fn demo_text(opts: &StepOptions) -> (String, StepReport) {
        let demo = crate::model::demo_pcb();
        write_with_stamp(&demo, "DemoBoard", opts, "2026-11-10T12:00:00")
    }

    /// Footprint definitions of the demo that have geometry (the holes have none).
    fn demo_defs_with_geometry(demo: &Pcb) -> Vec<String> {
        let mut defs: Vec<String> = demo
            .footprints
            .iter()
            .filter(|f| demo.def_of(f).is_some_and(|d| !d.bodies.is_empty() || !d.models.is_empty()))
            .map(|f| f.footprint.clone())
            .collect();
        defs.sort();
        defs.dedup();
        defs
    }

    #[test]
    fn demo_has_one_shape_per_footprint_definition_and_one_instance_per_footprint() {
        let demo = crate::model::demo_pcb();
        let (step, report) = demo_text(&StepOptions::default());
        let p = parse(&step);
        let defs = demo_defs_with_geometry(&demo);
        let with_geometry = demo.footprints.iter().filter(|f| defs.contains(&f.footprint)).count();
        assert_eq!(report.definitions, defs.len(), "one definition per distinct footprint with geometry");
        assert_eq!(report.instances, with_geometry, "one instance per placed footprint with geometry");
        assert!(report.skipped.iter().all(|(_, why)| why == "no geometry"), "{:?}", report.skipped);
        // Each definition has one geometry representation named after it.
        for d in &defs {
            let named = p
                .bodies
                .values()
                .filter(|b| {
                    [
                        "FACETED_BREP_SHAPE_REPRESENTATION",
                        "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
                        "SHAPE_REPRESENTATION",
                    ]
                    .iter()
                    .any(|k| b.starts_with(&format!("{k}('{d}'")))
                })
                .count();
            assert_eq!(named, 1, "one shape representation for {d}");
        }
        // Each instance is a mapped item, an occurrence and a placement.
        assert_eq!(count(&p, "MAPPED_ITEM"), with_geometry);
        assert_eq!(count(&p, "NEXT_ASSEMBLY_USAGE_OCCURRENCE"), with_geometry);
        assert_eq!(count(&p, "ITEM_DEFINED_TRANSFORMATION"), with_geometry);
        assert_eq!(count(&p, "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION"), with_geometry);
        assert_eq!(count(&p, "REPRESENTATION_MAP"), defs.len());
        // Products: the board, one per definition, one per instance.
        assert_eq!(count(&p, "PRODUCT"), 1 + defs.len() + with_geometry);
    }

    #[test]
    fn demo_geometry_is_written_once_per_definition() {
        let demo = crate::model::demo_pcb();
        let (full, _) = demo_text(&StepOptions::default());
        let (board, _) = demo_text(&StepOptions {
            components: false,
            ..Default::default()
        });
        let (p, q) = (parse(&full), parse(&board));
        // Triangles of the parts, counted once per definition (what the file should hold).
        let mut part_tris = 0;
        for d in demo_defs_with_geometry(&demo) {
            let def = demo.fp_defs.get(&d).unwrap();
            let meshes: Vec<Mesh> = def.bodies.iter().map(build::body_mesh).collect();
            part_tris += triangles_in(&meshes);
        }
        assert_eq!(count(&p, "POLY_LOOP") - count(&q, "POLY_LOOP"), part_tris);
    }

    #[test]
    fn options_leave_parts_out() {
        let (_, all) = demo_text(&StepOptions::default());
        let (_, board_only) = demo_text(&StepOptions {
            components: false,
            ..Default::default()
        });
        assert_eq!(board_only.instances, 0);
        assert_eq!(board_only.definitions, 0);
        let (_, no_u1) = demo_text(&StepOptions {
            exclude: vec!["U1".into()],
            ..Default::default()
        });
        assert_eq!(no_u1.instances, all.instances - 1);
        assert!(no_u1.skipped.iter().any(|(r, why)| r == "U1" && why == "excluded"));
        let hidden = ModelContext {
            hidden: vec!["R1".into()],
            ..Default::default()
        };
        let (step, fitted) = demo_text(&StepOptions {
            ctx: hidden,
            ..Default::default()
        });
        assert_eq!(fitted.instances, all.instances - 1);
        assert!(fitted.skipped.iter().any(|(r, why)| r == "R1" && why.contains("not mounted")));
        parse(&step);
    }

    #[test]
    fn demo_assembly_writes_and_parses() {
        let demo = crate::model::demo_pcb();
        let meshes = crate::mesh3d::build::assembly(&demo);
        let step = write_meshes_at(&meshes, "DemoBoard", "2026-11-10T12:00:00");
        let p = parse(&step);
        let tris = triangles_in(&meshes);
        assert_eq!(count(&p, "POLY_LOOP"), tris, "one POLY_LOOP per usable triangle");
        assert_eq!(count(&p, "ADVANCED_FACE"), tris);
        eprintln!(
            "STEP meshes-only demo: {} bytes, {} entities, {} triangles",
            step.len(),
            entity_count(&step),
            tris
        );
    }

    #[test]
    fn demo_size_report() {
        let (step, report) = demo_text(&StepOptions::default());
        let (board, _) = demo_text(&StepOptions {
            components: false,
            ..Default::default()
        });
        eprintln!(
            "STEP demo: {} bytes, {} entities ({} definitions, {} instances); board only {} bytes",
            step.len(),
            entity_count(&step),
            report.definitions,
            report.instances,
            board.len()
        );
        assert!(entity_count(&step) > 0);
    }

    #[test]
    fn iso_time_has_the_expected_shape() {
        let s = iso_now();
        assert_eq!(s.len(), 19, "{s}");
        assert!(s.starts_with("20"), "{s}");
        assert_eq!(&s[10..11], "T", "{s}");
    }

    /// A STEP model placed as a footprint's model: the definition embeds it, instances reuse it.
    #[test]
    fn hand_written_model_is_embedded_once_per_definition() {
        use crate::model::ModelRef;
        use crate::units::Nm;
        let dir = std::env::temp_dir().join(format!("pcbcraft-g10-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("box.step");
        std::fs::write(&file, step_embed::tests::tiny_box_step([1.0, 3.0, 2.0, 5.0, 0.0, 4.0])).unwrap();
        let mut demo = crate::model::demo_pcb();
        let target = demo.footprints.iter().find(|f| f.footprint == "RES-0603").unwrap().footprint.clone();
        let def = demo.fp_defs.get_mut(&target).unwrap();
        def.models = vec![ModelRef {
            path: file.display().to_string(),
            offset: [Nm::ZERO; 3],
            rot_deg: [0.0; 3],
            scale: 1.0,
        }];
        let (step, report) = write_with_stamp(&demo, "Model", &StepOptions::default(), "2026-11-10T12:00:00");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(report.embedded_definitions, 1, "{:?}", report.notes);
        assert_eq!(report.embedded_models, 1);
        assert_eq!(
            report.instances,
            demo.footprints.iter().filter(|f| f.footprint == target).count()
                + demo
                    .footprints
                    .iter()
                    .filter(|f| f.footprint != target && !f.footprint.starts_with("HOLE"))
                    .count()
        );
        let p = parse(&step);
        assert_eq!(count(&p, "MANIFOLD_SOLID_BREP"), 1, "the model's solid is written once");
    }

    /// Reads the file back with the STEP reader of the interop module.
    #[test]
    #[ignore = "needs the STEP reader (interop::step::load), wave G1-G3"]
    fn round_trip_through_the_reader() {
        let demo = crate::model::demo_pcb();
        let step = write(&demo, "DemoBoard");
        let loaded = crate::interop::step::load(&step, 0.05).expect("reads back");
        let (lo, hi) = loaded.value.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), m| {
            let (a, b) = m.bounds();
            (
                [lo[0].min(a[0]), lo[1].min(a[1]), lo[2].min(a[2])],
                [hi[0].max(b[0]), hi[1].max(b[1]), hi[2].max(b[2])],
            )
        });
        assert!(((hi[0] - lo[0]) - 80.0).abs() < 0.5, "board width {}", hi[0] - lo[0]);
        assert!(((hi[1] - lo[1]) - 64.0).abs() < 0.5, "board depth {}", hi[1] - lo[1]);
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;

    const STAMP: &str = "2026-11-10T12:00:00";

    fn demo(opts: &StepOptions) -> (String, StepReport) {
        write_with_stamp(&crate::model::demo_pcb(), "DemoBoard", opts, STAMP)
    }

    #[test]
    fn the_holes_switch_changes_the_board() {
        let (with, _) = demo(&StepOptions::default());
        let (without, _) = demo(&StepOptions {
            holes: false,
            ..Default::default()
        });
        assert_ne!(with, without, "the board without its holes is another solid");
        assert!(entity_count(&without) <= entity_count(&with));
    }

    #[test]
    fn the_components_switch_leaves_out_the_bodies() {
        let (all, rep) = demo(&StepOptions::default());
        let (board, board_rep) = demo(&StepOptions {
            components: false,
            ..Default::default()
        });
        assert!(rep.instances > 0);
        assert_eq!(board_rep.instances, 0, "board only: no instances");
        assert!(entity_count(&board) < entity_count(&all));
    }

    #[test]
    fn a_board_with_no_shape_writes_its_parts_but_no_board_body() {
        let pcb = Pcb {
            no_board: true,
            ..Pcb::default()
        };
        let (text, report) = write_with(&pcb, "NoShape", &StepOptions::default());
        assert_eq!(report.board_bodies, 0, "no board body");
        assert!(text.contains("ISO-10303-21"), "still a STEP file");
    }
}
