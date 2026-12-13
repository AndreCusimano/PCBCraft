//! What the MCP tools do. Runs on the UI thread, so every change shows up live and
//! goes through the same undo history as the person's own edits.

use super::*;
use crate::units::{Nm, Pt};
use serde_json::{json, Value};

type R = Result<Value, String>;

fn arg_str<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn arg_f(a: &Value, k: &str) -> Option<f32> {
    a.get(k).and_then(Value::as_f64).map(|v| v as f32)
}

fn need_f(a: &Value, k: &str) -> Result<f32, String> {
    arg_f(a, k).ok_or_else(|| format!("'{k}' (a number) is required"))
}

/// Board lengths from mm inputs: read as f64 and stored as exact nanometres.
fn arg_nm(a: &Value, k: &str) -> Option<Nm> {
    a.get(k).and_then(Value::as_f64).map(Nm::from_mm)
}

fn need_nm(a: &Value, k: &str) -> Result<Nm, String> {
    arg_nm(a, k).ok_or_else(|| format!("'{k}' (a number) is required"))
}

/// Names of the copper layers of a board, top to bottom, for messages.
fn copper_names(p: &Pcb) -> String {
    p.stackup.copper_layers().iter().map(|l| l.name()).collect::<Vec<_>>().join(", ")
}

/// The stackup as the MCP tools report it: one entry per row, top to bottom.
fn stackup_json(p: &Pcb) -> Value {
    Value::Array(
        p.stackup
            .layers
            .iter()
            .map(|l| {
                json!({
                    "name": l.name,
                    "type": l.kind.label(),
                    "thickness_mm": l.thickness.mm(),
                    "material": l.material,
                    "dk": l.dk,
                })
            })
            .collect(),
    )
}

/// The name of a net for the MCP tools: null for no net.
fn net_name(p: &Pcb, id: NetId) -> Value {
    p.net(id).map_or(Value::Null, |n| Value::String(n.name.clone()))
}

/// A pad number, given as text ("1") or as a number (1).
fn arg_pad(a: &Value) -> Option<String> {
    match a.get("pad")? {
        Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Quarter turns; also accepts degrees.
/// The mirror flags of a part argument: `mirror_x` (or its older name `mirror`) and `mirror_y`; None when not given.
fn arg_mirror(a: &Value) -> (Option<bool>, Option<bool>) {
    let x = a.get("mirror_x").or_else(|| a.get("mirror")).and_then(Value::as_bool);
    (x, a.get("mirror_y").and_then(Value::as_bool))
}

fn arg_rot(a: &Value) -> Option<u8> {
    let r = a.get("rotation").and_then(Value::as_f64)?;
    let q = if r.abs() > 3.0 { (r / 90.0).round() } else { r.round() };
    Some((q as i64).rem_euclid(4) as u8)
}

/// Footprint rotation in degrees, in [0, 360). `"rotation"` is in degrees; `"quarter_turns"` (0-3) is taken when given.
fn arg_rot_deg(a: &Value) -> Option<f32> {
    let deg = match a.get("quarter_turns").and_then(Value::as_f64) {
        Some(q) => q * 90.0,
        None => a.get("rotation").and_then(Value::as_f64)?,
    };
    Some((deg as f32).rem_euclid(360.0))
}

fn arg_points(a: &Value) -> Result<Vec<[f32; 2]>, String> {
    let pts: Vec<[f32; 2]> = a
        .get("points")
        .and_then(Value::as_array)
        .ok_or("'points' must be a list of [x, y]")?
        .iter()
        .filter_map(|p| {
            let p = p.as_array()?;
            Some([p.first()?.as_f64()? as f32, p.get(1)?.as_f64()? as f32])
        })
        .collect();
    if pts.len() < 2 {
        return Err("At least two [x, y] points are needed".into());
    }
    Ok(pts)
}

/// Like `arg_points`, for board tracks: [x, y] in mm, stored as nanometres.
fn arg_board_points(a: &Value) -> Result<Vec<Pt>, String> {
    let pts: Vec<Pt> = a
        .get("points")
        .and_then(Value::as_array)
        .ok_or("'points' must be a list of [x, y]")?
        .iter()
        .filter_map(|p| {
            let p = p.as_array()?;
            Some([Nm::from_mm(p.first()?.as_f64()?), Nm::from_mm(p.get(1)?.as_f64()?)])
        })
        .collect();
    if pts.len() < 2 {
        return Err("At least two [x, y] points are needed".into());
    }
    Ok(pts)
}

fn kind_name(k: &DocKind) -> &'static str {
    match k {
        DocKind::Sheet(_) => "schematic",
        DocKind::Pcb(_) => "pcb",
        DocKind::Bom => "bom",
        DocKind::Script(_) => "script",
        DocKind::Stackup(_) => "stackup",
        DocKind::Rules(_) => "rules",
        DocKind::Library(_) => "library",
        DocKind::Variants => "variants",
        DocKind::OutJob(_) => "outjob",
        DocKind::Drawing(_) => "drawing",
        DocKind::Assembly(_) => "assembly",
        DocKind::SheetTemplate(_) => "sheet_template",
        DocKind::LibDoc(_) => "library_view",
    }
}

/// The symbol name for a symbol the tools were given: a name, an old kind, or a short alias.
fn symbol_any(lib: &Library, s: &str) -> Option<String> {
    let alias = match s.trim().to_ascii_lowercase().as_str() {
        "power" | "vcc" => Some("Power Port"),
        "ground" | "gnd" => Some("Ground Port"),
        "port" => Some("Sheet Port"),
        _ => None,
    };
    alias.map(str::to_string).or_else(|| lib.symbol_from_name(s))
}

fn r1(v: f32) -> f64 {
    (v as f64 * 1000.0).round() / 1000.0
}

impl WorkbenchApp {
    /// AI connection: (on, tool calls in the last minute).
    pub(super) fn mcp_status(&self) -> (bool, usize) {
        match &self.mcp {
            Some(m) => (true, m.recent()),
            None => (false, 0),
        }
    }

    pub(super) fn mcp_start(&mut self, ctx: &egui::Context) {
        if self.mcp.is_some() {
            return;
        }
        let c = ctx.clone();
        match mcp::start(self.prefs.mcp_port, move || c.request_repaint()) {
            Ok(m) => {
                self.mcp = Some(m);
                self.mcp_error = None;
            }
            Err(e) => {
                self.mcp_error = Some(e.clone());
                self.add_message(MsgClass::Warning, "MCP", "AI Assistant", e, None);
            }
        }
    }

    pub(super) fn mcp_stop(&mut self) {
        self.mcp = None;
    }

    /// Runs the tool calls that arrived since the last frame.
    pub(super) fn mcp_pump(&mut self, ctx: &egui::Context) {
        let calls: Vec<mcp::McpCall> = match &self.mcp {
            Some(m) => m.calls.try_iter().collect(),
            None => return,
        };
        for call in calls {
            let res = self.mcp_call(&call.tool, &call.args);
            // A tool may have placed or removed objects: the ids and the project library follow (libsync).
            self.uids_dirty = true;
            let time = chrono::Local::now().format("%H:%M:%S").to_string();
            let note = match &res {
                Ok(_) => call.tool.clone(),
                Err(e) => format!("{} → {e}", call.tool),
            };
            self.mcp_log.push((time, note, res.is_ok()));
            if self.mcp_log.len() > 200 {
                self.mcp_log.remove(0);
            }
            self.status = format!("AI assistant: {}", call.tool.replace('_', " "));
            let _ = call.reply.send(res);
            ctx.request_repaint();
        }
    }

    pub(super) fn mcp_find_doc(&self, a: &Value, want: Option<u8>) -> Result<u64, String> {
        let fits = |k: &DocKind| match want {
            Some(1) => matches!(k, DocKind::Sheet(_)),
            Some(2) => matches!(k, DocKind::Pcb(_)),
            _ => true,
        };
        let what = match want {
            Some(1) => "schematic",
            Some(2) => "PCB",
            _ => "document",
        };
        if let Some(q) = arg_str(a, "document") {
            let all = self.ws.projects.iter().flat_map(|p| p.docs.iter());
            let d = all
                .clone()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| all.clone().find(|d| stem(&d.name).eq_ignore_ascii_case(q) && fits(&d.kind)))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            if !fits(&d.kind) {
                return Err(format!("{} is not a {what}", d.name));
            }
            return Ok(d.id);
        }
        if let Some(id) = self.active.filter(|id| find_doc(&self.ws, *id).is_some_and(|d| fits(&d.kind))) {
            return Ok(id);
        }
        let pi = self.active.and_then(|id| project_of(&self.ws, id));
        let in_proj = pi.and_then(|pi| self.ws.projects[pi].docs.iter().find(|d| fits(&d.kind)).map(|d| d.id));
        in_proj
            .or_else(|| self.ws.projects.iter().flat_map(|p| p.docs.iter()).find(|d| fits(&d.kind)).map(|d| d.id))
            .ok_or_else(|| format!("There is no {what} in the workspace yet; create one with create_document"))
    }

    pub(super) fn mcp_find_project(&self, a: &Value) -> Result<usize, String> {
        if let Some(q) = arg_str(a, "project") {
            return self
                .ws
                .projects
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(q) || stem(&p.name).eq_ignore_ascii_case(q))
                .ok_or_else(|| format!("No project called '{q}'"));
        }
        if let Some(pi) = self.active.and_then(|id| project_of(&self.ws, id)) {
            return Ok(pi);
        }
        if self.ws.projects.is_empty() {
            return Err("The workspace has no projects; create one with create_project".into());
        }
        Ok(self.ws.projects.len() - 1)
    }

    /// Opens `id` and runs `f` on its schematic with undo.
    /// A fresh uid for an object the tools are about to add (the object is returned with it).
    pub(super) fn new_uid(&mut self) -> u64 {
        let uid = self.ws.next_id;
        self.ws.next_id += 1;
        uid
    }

    pub(super) fn mcp_edit_sheet(&mut self, id: u64, f: impl FnOnce(&mut Sheet) -> R) -> R {
        self.open_doc(id);
        let mut out = Err("Not a schematic".to_string());
        self.with_sheet(|s, st| {
            let before = s.clone();
            out = f(s);
            if out.is_ok() {
                st.undo.push(before);
                st.redo.clear();
                true
            } else {
                *s = before;
                false
            }
        });
        out
    }

    pub(super) fn mcp_edit_pcb(&mut self, id: u64, f: impl FnOnce(&mut Pcb) -> R) -> R {
        self.open_doc(id);
        let mut out = Err("Not a PCB".to_string());
        self.with_pcb(|p, st| {
            let before = p.clone();
            out = f(p);
            if out.is_ok() {
                st.undo.push(before);
                st.redo.clear();
                true
            } else {
                *p = before;
                false
            }
        });
        out
    }

    fn messages_since(&self, n: usize) -> Vec<Value> {
        self.messages[n.min(self.messages.len())..]
            .iter()
            .map(|m| {
                let class = match m.class {
                    MsgClass::Error => "error",
                    MsgClass::Warning => "warning",
                    MsgClass::Info => "info",
                };
                json!({"class": class, "document": m.doc, "source": m.source, "message": m.text})
            })
            .collect()
    }

    fn lib_json(c: &LibComponent) -> Value {
        json!({
            "name": c.name, "description": c.description,
            "symbol": c.symbol, "footprint": c.footprints.first(), "footprints": c.footprints, "value": c.value,
            "parameters": c.params.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect::<serde_json::Map<String, Value>>(),
        })
    }

    pub(super) fn mcp_call(&mut self, tool: &str, a: &Value) -> R {
        match tool {
            "get_workspace" => {
                let projects: Vec<Value> = self
                    .ws
                    .projects
                    .iter()
                    .map(|p| {
                        json!({
                            "name": p.name,
                            "variants": p.variants,
                            "documents": p.docs.iter().map(|d| json!({"id": d.id, "name": d.name, "type": kind_name(&d.kind),
                                "modified": self.states.get(&d.id).is_some_and(|s| s.modified)})).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                Ok(json!({
                    "workspace": self.ws.name,
                    "saved_as": self.ws_path.as_ref().map(|p| p.display().to_string()),
                    "open_document": self.active.and_then(|id| find_doc(&self.ws, id)).map(|d| d.name.clone()),
                    "open_tabs": self.tabs.iter().filter_map(|id| find_doc(&self.ws, *id)).map(|d| d.name.clone()).collect::<Vec<_>>(),
                    "projects": projects,
                    "component_library": self.lib.file().display().to_string(),
                    "library_components": self.lib.items.len(),
                }))
            }
            "open_document" => {
                let id = self.mcp_find_doc(a, None)?;
                self.open_doc(id);
                Ok(json!({"opened": find_doc(&self.ws, id).map(|d| d.name.clone())}))
            }
            "create_project" => {
                let mut name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
                if !name.to_ascii_lowercase().ends_with(".prjpcb") {
                    name.push_str(".PrjPcb");
                }
                if self.ws.projects.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
                    return Err(format!("A project called {name} already exists"));
                }
                self.ws.projects.push(Project::new(name.clone()));
                let pi = self.ws.projects.len() - 1;
                self.expanded.insert(format!("p{pi}"));
                self.tree_sel = Some(format!("p{pi}"));
                Ok(json!({"created": name}))
            }
            "create_document" => {
                let pi = self.mcp_find_project(a)?;
                let kind = match arg_str(a, "type").unwrap_or("").to_ascii_lowercase().as_str() {
                    "schematic" | "sheet" | "schdoc" => NewKind::Sheet,
                    "pcb" | "board" | "pcbdoc" => NewKind::Pcb,
                    "bom" => NewKind::Bom,
                    "script" => NewKind::Script,
                    "stackup" => NewKind::Stackup,
                    "rules" => NewKind::Rules,
                    "library" => NewKind::Library,
                    "variants" => NewKind::Variants,
                    "outjob" => NewKind::OutJob,
                    "drawing" => NewKind::Drawing,
                    "assembly" => NewKind::Assembly,
                    other => {
                        return Err(format!(
                            "Unknown document type '{other}' (schematic, pcb, bom, script, stackup, rules, library, variants, outjob, drawing, assembly)"
                        ))
                    }
                };
                if kind == NewKind::Variants && self.ws.projects[pi].docs.iter().any(|d| matches!(d.kind, DocKind::Variants)) {
                    return Err(format!("Project {} already has a Variants document", self.ws.projects[pi].name));
                }
                let id = self.add_doc(pi, kind);
                Ok(json!({"created": find_doc(&self.ws, id).map(|d| d.name.clone()), "id": id, "project": self.ws.projects[pi].name}))
            }
            "get_schematic" => {
                let id = self.mcp_find_doc(a, Some(1))?;
                let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
                let DocKind::Sheet(s) = &d.kind else { return Err("Not a schematic".into()) };
                let k = sheet::title_block::source_for(&self.ws, id).map_or(1.0, |t| t.k);
                let paper = sheet::paper_rect(s, k);
                let unit_mm = sheet::title_block::source_for(&self.ws, id).map_or(crate::model::DEFAULT_UNIT_MM, |t| t.tpl.unit_mm);
                Ok(json!({
                    "document": d.name,
                    "units": "sheet units (stored numbers): 10 per U; 1 U = unit_mm (template, 2.54 mm = 100 mil by default); x right, y down",
                    "unit_mm": unit_mm,
                    "paper": {"name": s.paper, "width": r1(paper.width()), "height": r1(paper.height())},
                    "grid": s.grid,
                    "parts": s.parts.iter().map(|p| json!({
                        "uid": p.uid, "designator": p.designator, "symbol": p.symbol, "value": p.value, "description": p.description,
                        "x": r1(p.pos[0]), "y": r1(p.pos[1]), "rotation": p.rot,
                        "pins": sheet::pins_world(s, p).iter().map(|q| [r1(q.x), r1(q.y)]).collect::<Vec<_>>(),
                    })).collect::<Vec<_>>(),
                    "wires": s.wires.iter().map(|w| w.points.iter().map(|q| [r1(q[0]), r1(q[1])]).collect::<Vec<_>>()).collect::<Vec<_>>(),
                    "net_labels": s.labels.iter().map(|l| json!({"text": l.text, "x": r1(l.pos[0]), "y": r1(l.pos[1])})).collect::<Vec<_>>(),
                    "parameters": s.params,
                }))
            }
            "place_part" => {
                let id = self.mcp_find_doc(a, Some(1))?;
                let (x, y) = (need_f(a, "x")?, need_f(a, "y")?);
                // Project library first, then the general library.
                let plib = crate::project::lookup::plib_of_doc(&self.ws, id).cloned();
                // symbol name, default value, description, and the library component (name and parameters) if any
                let (name, mut value, mut description, component, params) = if let Some(n) = arg_str(a, "library_component") {
                    let c =
                        crate::project::lookup::component_in(plib.as_ref(), Some(&self.lib), n).ok_or_else(|| format!("No library component called '{n}'"))?;
                    let sym = c
                        .symbol
                        .clone()
                        .ok_or_else(|| format!("{} has no schematic symbol; place it on the PCB with place_footprint", c.name))?;
                    (sym, c.value.clone(), c.description.clone(), c.name.clone(), c.params.clone())
                } else {
                    let sym = arg_str(a, "symbol").ok_or("Give 'library_component' or 'symbol'")?;
                    let name = crate::project::lookup::symbol_name_in(plib.as_ref(), &self.lib, sym)
                        .or_else(|| symbol_any(&self.lib, sym))
                        .ok_or_else(|| format!("Unknown symbol '{sym}'"))?;
                    let value = crate::project::lookup::symbol_in(plib.as_ref(), Some(&self.lib), &name)
                        .map(|d| d.default_value)
                        .unwrap_or_default();
                    (name, value, String::new(), String::new(), vec![])
                };
                let def = crate::project::lookup::symbol_in(plib.as_ref(), Some(&self.lib), &name).ok_or_else(|| format!("No symbol definition for {name}"))?;
                if let Some(v) = arg_str(a, "value") {
                    value = v.to_string();
                }
                if let Some(v) = arg_str(a, "description") {
                    description = v.to_string();
                }
                let rot = arg_rot(a).unwrap_or(0);
                let (mirror_x, mirror_y) = arg_mirror(a);
                let want_des = arg_str(a, "designator").map(str::to_string);
                let uid = self.new_uid();
                // A multi-part symbol places all of its parts as one group (uids for parts 2.. are taken here).
                let multi = def.power.is_none() && def.parts_count() > 1;
                let extra: Vec<u64> = if multi {
                    (1..def.parts_count()).map(|_| self.new_uid()).collect()
                } else {
                    vec![]
                };
                // Designators of the other schematics of the project: a new one is numbered after them too.
                let others = crate::project::lookup::project_of_doc(&self.ws, id)
                    .map(|p| sheet::other_designators(p, id))
                    .unwrap_or_default();
                self.mcp_edit_sheet(id, |s| {
                    s.symbols.entry(name.clone()).or_insert(def.clone());
                    let (is_power, prefix) = s
                        .symbols
                        .get(&name)
                        .map(|d| (d.power.is_some(), d.prefix.clone()))
                        .ok_or_else(|| format!("No symbol definition for {name}"))?;
                    let designator = if is_power {
                        String::new()
                    } else if let Some(d) = want_des {
                        if s.parts.iter().any(|p| p.designator.eq_ignore_ascii_case(&d)) {
                            return Err(format!("{d} is already used on this sheet"));
                        }
                        if others.iter().any(|o| o.eq_ignore_ascii_case(&d)) {
                            return Err(format!("{d} is already used on another sheet of the project"));
                        }
                        d
                    } else {
                        sheet::next_designator(s.parts.iter().map(|p| p.designator.as_str()).chain(others.iter().map(String::as_str)), &prefix)
                    };
                    if multi {
                        let sdef = s.symbols.get(&name).cloned().ok_or_else(|| format!("No symbol definition for {name}"))?;
                        let idx = sheet::multipart::place_group(s, &name, &sdef, [x, y], rot, &designator, &value, &component, &params);
                        let mut uids = vec![uid];
                        uids.extend(extra.iter().copied());
                        for (&i, u) in idx.iter().zip(uids.iter()) {
                            s.parts[i].uid = *u;
                            s.parts[i].mirror_x = mirror_x.unwrap_or(false);
                            s.parts[i].mirror_y = mirror_y.unwrap_or(false);
                        }
                        let pins: Vec<[f64; 2]> = idx
                            .iter()
                            .flat_map(|&i| sheet::pins_world(s, &s.parts[i]).into_iter().map(|q| [r1(q.x), r1(q.y)]).collect::<Vec<_>>())
                            .collect();
                        return Ok(json!({"placed": designator, "uid": uid, "uids": uids, "parts": idx.len(), "symbol": name, "value": value, "pins": pins}));
                    }
                    let part = Part {
                        uid,
                        symbol: name.clone(),
                        pos: [x, y],
                        rot,
                        designator: designator.clone(),
                        value: value.clone(),
                        description,
                        component,
                        mirror_x: mirror_x.unwrap_or(false),
                        mirror_y: mirror_y.unwrap_or(false),
                        part: 0,
                        params,
                        hide_comment: crate::model::test_point::new_part_hides_comment(&name),
                        ..Default::default()
                    };
                    let pins: Vec<[f64; 2]> = sheet::pins_world(s, &part).iter().map(|q| [r1(q.x), r1(q.y)]).collect();
                    s.parts.push(part);
                    Ok(json!({"placed": designator, "uid": uid, "symbol": name, "value": value, "pins": pins}))
                })
            }
            "add_wire" => {
                let id = self.mcp_find_doc(a, Some(1))?;
                let pts = arg_points(a)?;
                self.mcp_edit_sheet(id, |s| {
                    s.wires.push(Wire {
                        color: None,
                        locked: false,
                        width: Default::default(),
                        net_no: 0,
                        points: pts.clone(),
                    });
                    Ok(json!({"wire_points": pts.len()}))
                })
            }
            "add_net_label" => {
                let id = self.mcp_find_doc(a, Some(1))?;
                let (x, y) = (need_f(a, "x")?, need_f(a, "y")?);
                let text = arg_str(a, "text").ok_or("'text' is required")?.to_string();
                self.mcp_edit_sheet(id, |s| {
                    s.labels.push(NetLabel {
                        locked: false,
                        rot: 0,
                        pos: [x, y],
                        text: text.clone(),
                        style: None,
                    });
                    Ok(json!({"net_label": text}))
                })
            }
            "edit_part" => {
                let id = self.mcp_find_doc(a, Some(1))?;
                let des = arg_str(a, "designator").ok_or("'designator' is required")?.to_string();
                let a = a.clone();
                self.mcp_edit_sheet(id, |s| {
                    let taken = arg_str(&a, "new_designator").is_some_and(|n| s.parts.iter().any(|p| p.designator.eq_ignore_ascii_case(n)));
                    let p = s.parts.iter_mut().find(|p| p.designator.eq_ignore_ascii_case(&des)).ok_or_else(|| format!("No part {des} on this sheet"))?;
                    if let Some(n) = arg_str(&a, "new_designator") {
                        if taken {
                            return Err(format!("{n} is already used"));
                        }
                        p.designator = n.to_string();
                    }
                    if let Some(v) = arg_str(&a, "value") {
                        p.value = v.to_string();
                    }
                    if let Some(v) = a.get("description").and_then(Value::as_str) {
                        p.description = v.to_string();
                    }
                    if let Some(x) = arg_f(&a, "x") {
                        p.pos[0] = x;
                    }
                    if let Some(y) = arg_f(&a, "y") {
                        p.pos[1] = y;
                    }
                    if let Some(r) = arg_rot(&a) {
                        p.rot = r;
                    }
                    let (mx, my) = arg_mirror(&a);
                    if let Some(v) = mx {
                        p.mirror_x = v;
                    }
                    if let Some(v) = my {
                        p.mirror_y = v;
                    }
                    Ok(json!({"designator": p.designator, "value": p.value, "x": p.pos[0], "y": p.pos[1], "rotation": p.rot, "mirror_x": p.mirror_x, "mirror_y": p.mirror_y}))
                })
            }
            "delete_part" => {
                let des = arg_str(a, "designator").ok_or("'designator' is required")?.to_string();
                let id = self.mcp_find_doc(a, None)?;
                match find_doc(&self.ws, id).map(|d| &d.kind) {
                    Some(DocKind::Sheet(_)) => self.mcp_edit_sheet(id, |s| {
                        let i = s
                            .parts
                            .iter()
                            .position(|p| p.designator.eq_ignore_ascii_case(&des))
                            .ok_or_else(|| format!("No part {des}"))?;
                        s.parts.remove(i);
                        Ok(json!({"deleted": des}))
                    }),
                    Some(DocKind::Pcb(_)) => self.mcp_edit_pcb(id, |p| {
                        let i = p
                            .footprints
                            .iter()
                            .position(|f| f.designator.eq_ignore_ascii_case(&des))
                            .ok_or_else(|| format!("No component {des}"))?;
                        p.footprints.remove(i);
                        Ok(json!({"deleted": des}))
                    }),
                    _ => Err("Name a schematic or PCB document".into()),
                }
            }
            "annotate_schematic" => {
                let id = self.mcp_find_doc(a, Some(1))?;
                self.open_doc(id);
                let mut n = 0;
                self.with_sheet(|s, st| {
                    n = sheet::annotate(s, st);
                    n > 0
                });
                Ok(json!({"renumbered": n}))
            }
            "place_line" | "place_keepout" | "place_dimension" | "place_room" | "place_board_note" | "place_board_shape" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                self.mcp_edit_pcb(id, |p| pcb::mcp_place(tool, a, p))
            }
            "get_pcb" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
                let DocKind::Pcb(p) = &d.kind else { return Err("Not a PCB".into()) };
                let disp = pcb::origin::display_origin(p);
                // The board's size (its bounds), not its far corner; with no board shape yet the size it was made with.
                let (bw, bh) = if p.has_board() { p.board_size() } else { (p.board_w, p.board_h) };
                Ok(json!({
                    "document": d.name,
                    "units": "mm from the board's top-left corner; x right, y down",
                    "origin": [p.origin[0].mm64(), p.origin[1].mm64()],
                    "origin_set": p.origin_set,
                    "display_origin": [disp[0].mm64(), disp[1].mm64()],
                    "board": {"width": bw.mm(), "height": bh.mm(), "corner_radius": p.corner.mm(), "grid": p.grid.mm(), "min_track_width": p.min_width.mm(), "outline": p.outline.as_ref().map(|o| o.iter().map(|q| [q[0].mm64(), q[1].mm64()]).collect::<Vec<_>>())},
                    "components": p.footprints.iter().map(|f| json!({
                        "uid": f.uid, "designator": f.designator, "footprint": f.footprint, "comment": f.comment,
                        "x": r1(f.pos[0].mm()), "y": r1(f.pos[1].mm()), "rotation": f.rot_deg, "side": if f.bottom { "bottom" } else { "top" },
                        "pads": pcb::pads_world(p, f).iter().map(|q| [r1(q.x), r1(q.y)]).collect::<Vec<_>>(),
                        "pad_nets": p.def_of(f).map_or(vec![], |d| d.pads.iter().map(|pad| json!({"pad": pad.number, "net": net_name(p, p.pad_net(f, &pad.number))})).collect::<Vec<_>>()),
                    })).collect::<Vec<_>>(),
                    "stackup": stackup_json(p),
                    "layers": p.bar_layers().iter().map(|l| l.name()).collect::<Vec<_>>(),
                    "nets": p.nets.iter().map(|n| {
                        let (tracks, vias, pads) = p.objects_on_net(n.id);
                        json!({"name": n.name, "class": n.class, "tracks": tracks, "vias": vias, "pads": pads})
                    }).collect::<Vec<_>>(),
                    "net_classes": p.net_classes.iter().map(|c| json!({"name": c.name, "track_width": c.track_width.mm(), "clearance": c.clearance.mm(),
                        "via_diameter": c.via_dia.mm(), "via_hole": c.via_hole.mm()})).collect::<Vec<_>>(),
                    "tracks": p.tracks.iter().enumerate().map(|(i, t)| json!({"index": i, "layer": t.layer.name(), "width": t.width.mm(),
                        "points": t.points.iter().map(|q| [r1(q[0].mm()), r1(q[1].mm())]).collect::<Vec<_>>(), "net": net_name(p, t.net)})).collect::<Vec<_>>(),
                    "vias": p.vias.iter().enumerate().map(|(i, v)| json!({"index": i, "x": r1(v.pos[0].mm()), "y": r1(v.pos[1].mm()), "diameter": v.dia.mm(), "hole": v.hole.mm(), "net": net_name(p, v.net)})).collect::<Vec<_>>(),
                    "texts": p.texts.iter().map(|t| json!({"text": t.text, "layer": t.layer.name(), "x": t.pos[0].mm(), "y": t.pos[1].mm(), "height": t.height.mm()})).collect::<Vec<_>>(),
                    "arcs": pcb::obj_copper::arcs_json(p),
                    "fills": pcb::obj_copper::fills_json(p),
                    "regions": pcb::obj_copper::regions_json(p),
                    "lines": pcb::lines_json(p), "keepouts": pcb::keepouts_json(p), "dimensions": pcb::dimensions_json(p), "rooms": pcb::rooms_json(p),
                }))
            }
            "place_footprint" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let (x, y) = (need_nm(a, "x")?, need_nm(a, "y")?);
                // Project library first, then the general library.
                let plib = crate::project::lookup::plib_of_doc(&self.ws, id).cloned();
                // footprint name, comment, and the library component name if any
                let (name, mut comment, component) = if let Some(n) = arg_str(a, "library_component") {
                    let c =
                        crate::project::lookup::component_in(plib.as_ref(), Some(&self.lib), n).ok_or_else(|| format!("No library component called '{n}'"))?;
                    let fp = c.footprints.first().cloned().ok_or_else(|| format!("{} has no footprint", c.name))?;
                    (fp, c.value.clone(), c.name.clone())
                } else {
                    let f = arg_str(a, "footprint").ok_or("Give 'library_component' or 'footprint'")?;
                    let name = crate::project::lookup::footprint_name_in(plib.as_ref(), &self.lib, f).ok_or_else(|| format!("Unknown footprint '{f}'"))?;
                    (name, String::new(), String::new())
                };
                let def =
                    crate::project::lookup::footprint_in(plib.as_ref(), Some(&self.lib), &name).ok_or_else(|| format!("No footprint definition for {name}"))?;
                let prefix = def.prefix.clone();
                if let Some(c) = arg_str(a, "comment") {
                    comment = c.to_string();
                }
                let rot_deg = arg_rot_deg(a).unwrap_or(0.0);
                let bottom = a.get("bottom").and_then(Value::as_bool).unwrap_or(false);
                let want = arg_str(a, "designator").map(str::to_string);
                let uid = self.new_uid();
                self.mcp_edit_pcb(id, |p| {
                    let des = match want {
                        Some(d) if p.footprints.iter().any(|f| f.designator.eq_ignore_ascii_case(&d)) => return Err(format!("{d} is already on the board")),
                        Some(d) => d,
                        None => sheet::next_designator(p.footprints.iter().map(|f| f.designator.as_str()), &prefix),
                    };
                    p.fp_defs.entry(name.clone()).or_insert(def);
                    p.ensure_def(&name);
                    let f = Footprint {
                        pad_connect: vec![],
                        pad_classes: vec![],
                        uid,
                        footprint: name.clone(),
                        designator: des.clone(),
                        comment,
                        pos: [x, y],
                        rot_deg,
                        bottom,
                        component,
                        locked: false,
                        pad_nets: vec![],
                        sch_uid: 0,
                        designator_style: None,
                        designator_offset: None,
                        designator_rot: 0.0,
                        show_designator: None,
                        hide_comment: false,
                    };
                    let pads: Vec<[f64; 2]> = pcb::pads_world(p, &f).iter().map(|q| [r1(q.x), r1(q.y)]).collect();
                    p.footprints.push(f);
                    Ok(json!({"placed": des, "uid": uid, "footprint": name, "pads": pads}))
                })
            }
            "move_footprint" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let des = arg_str(a, "designator").ok_or("'designator' is required")?.to_string();
                let a = a.clone();
                self.mcp_edit_pcb(id, |p| {
                    let i = p
                        .footprints
                        .iter()
                        .position(|f| f.designator.eq_ignore_ascii_case(&des))
                        .ok_or_else(|| format!("No component {des}"))?;
                    {
                        let f = &mut p.footprints[i];
                        if let Some(x) = arg_nm(&a, "x") {
                            f.pos[0] = x;
                        }
                        if let Some(y) = arg_nm(&a, "y") {
                            f.pos[1] = y;
                        }
                        if let Some(r) = arg_rot_deg(&a) {
                            f.rot_deg = r;
                        }
                        if let Some(b) = a.get("bottom").and_then(Value::as_bool) {
                            f.bottom = b;
                        }
                    }
                    let f = &p.footprints[i];
                    let pads: Vec<[f64; 2]> = pcb::pads_world(p, f).iter().map(|q| [r1(q.x), r1(q.y)]).collect();
                    Ok(json!({"designator": f.designator, "x": f.pos[0].mm(), "y": f.pos[1].mm(), "rotation": f.rot_deg, "bottom": f.bottom, "pads": pads}))
                })
            }
            "add_track" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let pts = arg_board_points(a)?;
                let name = arg_str(a, "layer").unwrap_or("Top Layer");
                let layer = match Layer::from_name(name) {
                    Some(l) if l.is_copper() => l,
                    _ => {
                        return Err(format!(
                            "Tracks go on a copper layer of the stackup (e.g. 'Top Layer', 'Bottom Layer', 'Mid-Layer 1'), not '{name}'"
                        ))
                    }
                };
                let width = arg_nm(a, "width").unwrap_or(Nm::from_mm_f32(self.prefs.route_width)).max(Nm::from_mm(0.05));
                self.mcp_edit_pcb(id, |p| {
                    if !p.stackup.copper_layers().contains(&layer) {
                        return Err(format!("This board has no {} (its copper layers are {})", layer.name(), copper_names(p)));
                    }
                    p.tracks.push(Track {
                        locked: false,
                        layer,
                        width,
                        points: pts.clone(),
                        net: NetId::NONE,
                    });
                    Ok(json!({"layer": layer.name(), "width": width.mm(), "points": pts.len()}))
                })
            }
            "add_via" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let (x, y) = (need_nm(a, "x")?, need_nm(a, "y")?);
                let dia = arg_nm(a, "diameter").unwrap_or(Nm::from_mm(0.8));
                let hole = arg_nm(a, "hole").unwrap_or(Nm::from_mm(0.4)).min(dia - Nm::from_mm(0.1)).max(Nm::from_mm(0.1));
                self.mcp_edit_pcb(id, |p| {
                    p.vias.push(Via {
                        pos: [x, y],
                        dia,
                        hole,
                        net: NetId::NONE,
                        ..Default::default()
                    });
                    Ok(json!({"via": [x.mm(), y.mm()], "diameter": dia.mm(), "hole": hole.mm()}))
                })
            }
            "add_net" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
                let class = arg_str(a, "class").unwrap_or(NetClass::DEFAULT).to_string();
                self.mcp_edit_pcb(id, |p| {
                    if p.net_by_name(&name).is_some() {
                        return Err(format!("A net called {name} already exists"));
                    }
                    if !p.net_classes.iter().any(|c| c.name == class) {
                        return Err(format!("No net class called {class}"));
                    }
                    let nid = p.add_net(&name, &class);
                    Ok(json!({"net": name, "id": nid.0, "class": class}))
                })
            }
            "rename_net" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
                let new_name = arg_str(a, "new_name").ok_or("'new_name' is required")?.to_string();
                self.mcp_edit_pcb(id, |p| {
                    let nid = p.net_by_name(&name).ok_or_else(|| format!("No net called {name}"))?;
                    p.rename_net(nid, &new_name)?;
                    Ok(json!({"net": new_name, "renamed_from": name}))
                })
            }
            "remove_net" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
                self.mcp_edit_pcb(id, |p| {
                    let nid = p.net_by_name(&name).ok_or_else(|| format!("No net called {name}"))?;
                    let (tracks, vias, pads) = p.objects_on_net(nid);
                    p.remove_net(nid);
                    Ok(json!({"removed": name, "tracks_cleared": tracks, "vias_cleared": vias, "pads_cleared": pads}))
                })
            }
            "set_net" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                // "" clears the net
                let net_text = a
                    .get("net")
                    .and_then(Value::as_str)
                    .ok_or("'net' (a net name, or \"\" for no net) is required")?
                    .trim()
                    .to_string();
                let track = a.get("track").and_then(Value::as_u64).map(|i| i as usize);
                let via = a.get("via").and_then(Value::as_u64).map(|i| i as usize);
                let footprint = arg_str(a, "footprint").map(str::to_string);
                let pad = arg_pad(a);
                let targets = [track.is_some(), via.is_some(), footprint.is_some()].iter().filter(|t| **t).count();
                if targets != 1 {
                    return Err("Give exactly one target: 'track' (index), 'via' (index), or 'footprint' with 'pad'".into());
                }
                if footprint.is_some() && pad.is_none() {
                    return Err("'pad' is required with 'footprint'".into());
                }
                if footprint.is_none() && pad.is_some() {
                    return Err("'pad' needs a 'footprint' designator".into());
                }
                self.mcp_edit_pcb(id, |p| {
                    let nid = if net_text.is_empty() {
                        NetId::NONE
                    } else {
                        p.net_by_name(&net_text)
                            .ok_or_else(|| format!("No net called {net_text}; add it with add_net"))?
                    };
                    if let Some(i) = track {
                        let t = p.tracks.get_mut(i).ok_or_else(|| format!("No track {i}"))?;
                        t.net = nid;
                        return Ok(json!({"track": i, "net": net_name(p, nid)}));
                    }
                    if let Some(i) = via {
                        let v = p.vias.get_mut(i).ok_or_else(|| format!("No via {i}"))?;
                        v.net = nid;
                        return Ok(json!({"via": i, "net": net_name(p, nid)}));
                    }
                    let des = footprint.clone().unwrap_or_default();
                    let fi = p
                        .footprints
                        .iter()
                        .position(|f| f.designator.eq_ignore_ascii_case(&des))
                        .ok_or_else(|| format!("No component {des}"))?;
                    let pad = pad.clone().unwrap_or_default();
                    let known = p.def_of(&p.footprints[fi]).is_some_and(|d| d.pads.iter().any(|q| q.number == pad));
                    if !known {
                        return Err(format!("{des} has no pad {pad}"));
                    }
                    p.set_pad_net(fi, &pad, nid);
                    Ok(json!({"footprint": des, "pad": pad, "net": net_name(p, nid)}))
                })
            }
            "add_net_class" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
                let (track_width, clearance) = (need_nm(a, "track_width")?, need_nm(a, "clearance")?);
                let (via_dia, via_hole) = (need_nm(a, "via_diameter")?, need_nm(a, "via_hole")?);
                if track_width <= Nm::ZERO || clearance < Nm::ZERO || via_hole <= Nm::ZERO || via_dia <= via_hole {
                    return Err("Widths and diameters must be above zero, the via hole smaller than its diameter, and the clearance zero or more".into());
                }
                self.mcp_edit_pcb(id, |p| {
                    if p.net_classes.iter().any(|c| c.name == name) {
                        return Err(format!("A net class called {name} already exists"));
                    }
                    p.net_classes.push(NetClass { name: name.clone(), track_width, clearance, via_dia, via_hole });
                    Ok(json!({"net_class": name, "track_width": track_width.mm(), "clearance": clearance.mm(), "via_diameter": via_dia.mm(), "via_hole": via_hole.mm()}))
                })
            }
            "place_arc" | "place_fill" | "place_region" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let width = Nm::from_mm_f32(self.prefs.route_width);
                self.mcp_edit_pcb(id, |p| pcb::obj_copper::mcp_place(tool, p, a, width))
            }
            "set_board_size" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let (w, h) = (need_nm(a, "width")?, need_nm(a, "height")?);
                let side = Nm::from_mm(5.0)..=Nm::from_mm(1000.0);
                if !side.contains(&w) || !side.contains(&h) {
                    return Err("Board sides must be between 5 and 1000 mm".into());
                }
                self.mcp_edit_pcb(id, |p| {
                    p.board_w = w;
                    p.board_h = h;
                    p.reset_outline_rect();
                    Ok(json!({"width": w.mm(), "height": h.mm()}))
                })
            }
            "set_board_outline" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let pts = arg_board_points(a)?;
                self.mcp_edit_pcb(id, |p| {
                    p.set_outline(pts.clone())?;
                    let (w, h) = p.board_size();
                    Ok(json!({"vertices": pts.len(), "width": w.mm(), "height": h.mm()}))
                })
            }
            "reset_board_outline" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                self.mcp_edit_pcb(id, |p| {
                    p.reset_outline_rect();
                    Ok(json!({"width": p.board_w.mm(), "height": p.board_h.mm(), "shape": "rectangle"}))
                })
            }
            "set_stackup_copper_layers" => {
                let id = self.mcp_find_doc(a, Some(2))?;
                let count = a.get("count").and_then(Value::as_u64).ok_or("'count' (2, 4, 6 or 8) is required")?;
                if ![2, 4, 6, 8].contains(&count) {
                    return Err(format!("'count' must be 2, 4, 6 or 8, not {count}"));
                }
                self.mcp_edit_pcb(id, |p| {
                    p.stackup = Stackup::with_copper_layers(count as usize);
                    Ok(json!({"copper_layers": copper_names(p), "total_thickness_mm": p.stackup.total_thickness().mm(), "stackup": stackup_json(p)}))
                })
            }
            "validate_project" => {
                let pi = self.mcp_find_project(a)?;
                let n = self.messages.len();
                self.compile(pi);
                Ok(json!({"project": self.ws.projects[pi].name, "messages": self.messages_since(n)}))
            }
            "update_pcb_from_schematic" => {
                let pi = self.mcp_find_project(a)?;
                // update_pcb works on the open project: open one of its schematics first.
                if let Some(id) = self.ws.projects[pi].docs.iter().find(|d| matches!(d.kind, DocKind::Sheet(_))).map(|d| d.id) {
                    self.open_doc(id);
                } else {
                    return Err(format!("{} has no schematic", self.ws.projects[pi].name));
                }
                let n = self.messages.len();
                self.update_pcb();
                Ok(json!({"messages": self.messages_since(n)}))
            }
            "get_messages" => {
                let limit = a.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
                let start = self.messages.len().saturating_sub(limit);
                Ok(json!({"messages": self.messages_since(start)}))
            }
            "list_library_components" => {
                let q = arg_str(a, "search").unwrap_or("");
                let cat = arg_str(a, "category")
                    .and_then(|c| library::CATEGORIES.iter().position(|x| x.eq_ignore_ascii_case(c)))
                    .unwrap_or(0);
                let items: Vec<Value> = self
                    .lib
                    .items
                    .iter()
                    .filter(|c| c.in_category(cat) && c.matches(q))
                    .map(Self::lib_json)
                    .collect();
                Ok(json!({"library": self.lib.file().display().to_string(), "count": items.len(), "components": items}))
            }
            "save_library_component" => {
                let name = arg_str(a, "name").ok_or("'name' is required")?.to_string();
                let fp = arg_str(a, "footprint").ok_or("'footprint' is required")?;
                let footprint = self.lib.footprint_from_name(fp).ok_or_else(|| format!("Unknown footprint '{fp}'"))?;
                let symbol = match arg_str(a, "symbol") {
                    None => None,
                    Some(s) if s.eq_ignore_ascii_case("none") => None,
                    Some(s) => Some(self.lib.symbol_from_name(s).ok_or_else(|| format!("Unknown symbol '{s}'"))?),
                };
                let params = a
                    .get("parameters")
                    .and_then(Value::as_object)
                    .map(|o| {
                        o.iter()
                            .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())))
                            .collect()
                    })
                    .unwrap_or_default();
                let existing = self.lib.find(&name);
                let pin_map = existing.map(|i| self.lib.items[i].pin_map.clone()).unwrap_or_default();
                // A component has one symbol: the one given replaces the old one (and its variant goes back to the default).
                let same_symbol = existing.is_some_and(|i| self.lib.items[i].symbol == symbol);
                let c = LibComponent {
                    links: Vec::new(),
                    name,
                    description: arg_str(a, "description").unwrap_or("").to_string(),
                    symbol,
                    footprints: vec![footprint],
                    pin_map,
                    value: arg_str(a, "value").unwrap_or("").to_string(),
                    params,
                    net_tie: existing.is_some_and(|i| self.lib.items[i].net_tie),
                    pin_swap: existing.map(|i| self.lib.items[i].pin_swap.clone()).unwrap_or_default(),
                    gate_swap: existing.is_some_and(|i| self.lib.items[i].gate_swap),
                    component_type: existing.map(|i| self.lib.items[i].component_type.clone()).unwrap_or_default(),
                    pin_maps: existing.map(|i| self.lib.items[i].pin_maps.clone()).unwrap_or_default(),
                    alt_symbols: vec![],
                    buy_links: existing.map(|i| self.lib.items[i].buy_links.clone()).unwrap_or_default(),
                    symbol_alt: if same_symbol {
                        existing.map_or(0, |i| self.lib.items[i].symbol_alt)
                    } else {
                        0
                    },
                };
                let i = self.lib.upsert(c, existing)?;
                self.lib_sel = i;
                Ok(json!({"saved": Self::lib_json(&self.lib.items[i]), "updated": existing.is_some(), "library": self.lib.file().display().to_string()}))
            }
            "delete_library_component" => {
                let name = arg_str(a, "name").ok_or("'name' is required")?;
                let i = self.lib.find(name).ok_or_else(|| format!("No library component called '{name}'"))?;
                let c = self.lib.remove(i)?;
                Ok(json!({"deleted": c.name}))
            }
            "save_workspace" => {
                let path = match arg_str(a, "path") {
                    Some(p) => PathBuf::from(p),
                    None => self.ws_path.clone().unwrap_or_else(|| self.default_save_path()),
                };
                let n = self.messages.len();
                self.save_to(path.clone(), false);
                if self.messages.len() > n {
                    return Err(self.messages.last().map(|m| m.text.clone()).unwrap_or_default());
                }
                Ok(json!({"saved": path.display().to_string()}))
            }
            "undo" => {
                let id = self.mcp_find_doc(a, None)?;
                self.open_doc(id);
                let mut done = false;
                self.with_sheet(|s, st| {
                    done = sheet::undo(s, st);
                    done
                });
                self.pcb_history(|p, st| {
                    done = done || pcb::undo(p, st);
                    done
                });
                Ok(json!({"undone": done}))
            }
            other => self.call_ext(other, a).unwrap_or_else(|| Err(format!("Unknown tool {other}"))),
        }
    }
}
