//! MCP tools for board geometry queries. Add tool schemas to `tools()` and handle them in `call`.

use super::*;
use crate::board::geom2d::{self, Shape};
use crate::model::{BoardItem, DocKind, Document, Layer, PadLayers, Pcb, Workspace};
use crate::units::Nm;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "PCB file name or id; defaults to the open PCB"});
    let layer = json!({"type": "string", "description": "Layer name, e.g. Top Layer, Bottom Layer, Mid-Layer 1, Top Solder, Top Paste"});
    let item = json!({
        "type": "object",
        "description": "One object. Use one key: pad ([designator, pad number], e.g. [\"R1\", \"1\"]), track / via / arc / fill / region / text / line / keepout (index in the board's list). A track is the union of its segments.",
        "properties": {
            "pad": {"type": "array", "items": {"type": "string"}, "minItems": 2, "maxItems": 2},
            "track": {"type": "integer"}, "via": {"type": "integer"}, "arc": {"type": "integer"}, "fill": {"type": "integer"},
            "region": {"type": "integer"}, "text": {"type": "integer"}, "line": {"type": "integer"}, "keepout": {"type": "integer"}
        }
    });
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t(
            "layer_area",
            "Copper (or mask, paste, silk) area of a PCB layer in mm² and the number of polygons after merging overlaps.",
            json!({"document": doc, "layer": layer}),
            &["layer"],
        ),
        t(
            "object_distance",
            "Smallest distance in mm between two board objects (0 when they overlap or touch), with the two nearest points. Without 'layer' each object is measured on its own copper layer; with it, both are measured on that layer.",
            json!({"document": doc, "a": item, "b": item, "layer": layer}),
            &["a", "b"],
        ),
    ]
}

/// The PCB a geometry tool works on: the named one, else the open one, else the first PCB.
fn geom_pcb<'a>(ws: &'a Workspace, active: Option<u64>, a: &Value) -> Result<&'a Pcb, String> {
    let is_pcb = |d: &Document| matches!(d.kind, DocKind::Pcb(_));
    let doc = match arg_str_geom(a, "document") {
        Some(q) => {
            let all = ws.projects.iter().flat_map(|p| p.docs.iter());
            let d = all
                .clone()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| all.clone().find(|d| stem(&d.name).eq_ignore_ascii_case(q)))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            if !is_pcb(d) {
                return Err(format!("{} is not a PCB", d.name));
            }
            d
        }
        None => active
            .and_then(|id| find_doc(ws, id))
            .filter(|d| is_pcb(d))
            .or_else(|| ws.projects.iter().flat_map(|p| p.docs.iter()).find(|d| is_pcb(d)))
            .ok_or("There is no PCB in the workspace yet; create one with create_document")?,
    };
    match &doc.kind {
        DocKind::Pcb(p) => Ok(p),
        _ => Err(format!("{} is not a PCB", doc.name)),
    }
}

fn arg_str_geom<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn need_layer(a: &Value, k: &str) -> Result<Layer, String> {
    let s = arg_str_geom(a, k).ok_or_else(|| format!("'{k}' (a layer name) is required"))?;
    Layer::from_name(s).ok_or_else(|| format!("Unknown layer '{s}'"))
}

fn index_of(a: &Value, k: &str) -> Option<usize> {
    a.get(k).and_then(Value::as_u64).map(|n| n as usize)
}

/// Copper layer a pad is measured on by default (its side, or Top for drilled pads).
fn pad_default_layer(pcb: &Pcb, fp: usize, pad: usize) -> Option<Layer> {
    let f = pcb.footprints.get(fp)?;
    let pd = pcb.def_of(f)?.pads.get(pad)?;
    let bottom = (pd.layers == PadLayers::Bottom) != f.bottom;
    Some(if pd.layers == PadLayers::Through || !bottom {
        Layer::Top
    } else {
        Layer::Bottom
    })
}

/// Resolves one object of an `object_distance` argument into board items and the layer they are
/// measured on by default.
fn parse_item(pcb: &Pcb, j: &Value) -> Result<(Vec<BoardItem>, Layer), String> {
    if let Some(pad) = j.get("pad").and_then(Value::as_array) {
        let des = pad.first().and_then(Value::as_str).unwrap_or("");
        let num = pad.get(1).and_then(Value::as_str).unwrap_or("");
        let fi = pcb
            .footprints
            .iter()
            .position(|f| f.designator.eq_ignore_ascii_case(des))
            .ok_or_else(|| format!("No footprint with designator '{des}'"))?;
        let def = pcb.def_of(&pcb.footprints[fi]).ok_or_else(|| format!("Footprint {des} has no definition"))?;
        let pi = def
            .pads
            .iter()
            .position(|p| p.number == num)
            .ok_or_else(|| format!("{des} has no pad '{num}'"))?;
        let layer = pad_default_layer(pcb, fi, pi).unwrap_or(Layer::Top);
        return Ok((vec![BoardItem::Pad { fp: fi, pad: pi }], layer));
    }
    if let Some(t) = index_of(j, "track") {
        let track = pcb.tracks.get(t).ok_or_else(|| format!("No track {t}"))?;
        let items = (0..track.points.len().saturating_sub(1))
            .map(|seg| BoardItem::TrackSeg { track: t, seg })
            .collect();
        return Ok((items, track.layer));
    }
    if let Some(i) = index_of(j, "via") {
        pcb.vias.get(i).ok_or_else(|| format!("No via {i}"))?;
        return Ok((vec![BoardItem::Via(i)], Layer::Top));
    }
    if let Some(i) = index_of(j, "arc") {
        let arc = pcb.arcs.get(i).ok_or_else(|| format!("No arc {i}"))?;
        return Ok((vec![BoardItem::Arc(i)], arc.layer));
    }
    if let Some(i) = index_of(j, "fill") {
        let f = pcb.fills.get(i).ok_or_else(|| format!("No fill {i}"))?;
        return Ok((vec![BoardItem::Fill(i)], f.layer));
    }
    if let Some(i) = index_of(j, "region") {
        let r = pcb.regions.get(i).ok_or_else(|| format!("No region {i}"))?;
        return Ok((vec![BoardItem::Region(i)], r.layer));
    }
    if let Some(i) = index_of(j, "text") {
        let t = pcb.texts.get(i).ok_or_else(|| format!("No text {i}"))?;
        return Ok((vec![BoardItem::Text(i)], t.layer));
    }
    if let Some(i) = index_of(j, "line") {
        let l = pcb.lines.get(i).ok_or_else(|| format!("No line {i}"))?;
        return Ok((vec![BoardItem::Line(i)], l.layer));
    }
    if let Some(i) = index_of(j, "keepout") {
        let k = pcb.keepouts.get(i).ok_or_else(|| format!("No keep-out {i}"))?;
        return Ok((vec![BoardItem::KeepOut(i)], k.layer.unwrap_or(Layer::KeepOut)));
    }
    Err("An object needs one of: pad [designator, number], track, via, arc, fill, region, text, line, keepout".into())
}

/// The shape of some items on one layer, merged.
fn shape_of(pcb: &Pcb, items: &[BoardItem], layer: Layer) -> Shape {
    let all: Shape = items.iter().flat_map(|it| geom2d::item_shape(pcb, *it, layer)).collect();
    geom2d::union(&all, &Vec::new())
}

fn mm_pair(p: [Nm; 2]) -> Value {
    json!([p[0].mm64(), p[1].mm64()])
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_geom(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "layer_area" => Some(self.geom_layer_area(a)),
            "object_distance" => Some(self.geom_object_distance(a)),
            _ => None,
        }
    }

    fn geom_layer_area(&self, a: &Value) -> Result<Value, String> {
        let pcb = geom_pcb(&self.ws, self.active, a)?;
        let layer = need_layer(a, "layer")?;
        let shape = geom2d::layer_shape(pcb, layer);
        let holes: usize = shape.iter().map(|p| p.holes.len()).sum();
        Ok(json!({
            "layer": layer.name(),
            "area_mm2": geom2d::area_mm2(&shape),
            "polygons": shape.len(),
            "holes": holes,
        }))
    }

    fn geom_object_distance(&self, a: &Value) -> Result<Value, String> {
        let pcb = geom_pcb(&self.ws, self.active, a)?;
        let common = if arg_str_geom(a, "layer").is_some() {
            Some(need_layer(a, "layer")?)
        } else {
            None
        };
        let ja = a.get("a").ok_or("'a' (an object) is required")?;
        let jb = a.get("b").ok_or("'b' (an object) is required")?;
        let (ia, la) = parse_item(pcb, ja)?;
        let (ib, lb) = parse_item(pcb, jb)?;
        let (la, lb) = (common.unwrap_or(la), common.unwrap_or(lb));
        let sa = shape_of(pcb, &ia, la);
        let sb = shape_of(pcb, &ib, lb);
        if sa.is_empty() {
            return Err(format!("'a' has no shape on {}", la.name()));
        }
        if sb.is_empty() {
            return Err(format!("'b' has no shape on {}", lb.name()));
        }
        let (d, pa, pb) = geom2d::distance(&sa, &sb);
        Ok(json!({
            "distance_mm": d.mm64(),
            "touching": d == Nm::ZERO,
            "a_layer": la.name(),
            "b_layer": lb.name(),
            "a_point_mm": mm_pair(pa),
            "b_point_mm": mm_pair(pb),
        }))
    }
}
