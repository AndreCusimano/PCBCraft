//! MCP tools for board connectivity and ratsnest: the copper clusters, the missing connections,
//! the unrouted nets and the shorts of a PCB. Read-only, so they don't touch the undo history.

use super::*;
use crate::board::conn_pours;
use crate::board::connectivity::{self, RatLine};
use crate::model::BoardItem;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    let doc = json!({"type": "string", "description": "Document file name or id; defaults to the open PCB"});
    let t = |name: &str, desc: &str| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": {"document": doc.clone()}, "required": []}});
    vec![
        t("get_connectivity", "Copper clusters of a PCB: groups of pads, track segments, vias, arcs, fills and regions that touch on a shared copper layer, with the nets each cluster carries."),
        t("get_ratsnest", "Ratsnest of a PCB: the missing connections (minimum spanning tree per net between its clusters), in mm, with net names."),
        t("get_unrouted", "Nets of a PCB that are not fully routed: the number of missing connections (clusters minus one) per net."),
        t("get_shorts", "Short circuits of a PCB: copper of different nets that touch, with the two items and the contact point in mm."),
    ]
}

/// Rounds to 1 micrometre, for the MCP output in mm.
fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn mm_point(p: crate::units::Pt) -> Value {
    json!([r3(p[0].mm64()), r3(p[1].mm64())])
}

/// Text that names a copper item for the MCP tools: "pad R1.2", "track 3 segment 0 on Top", ...
fn item_text(pcb: &Pcb, item: BoardItem) -> String {
    let layer_of = |l: Layer| l.name();
    match item {
        BoardItem::Pad { fp, pad } => {
            let number = pcb
                .footprints
                .get(fp)
                .and_then(|f| pcb.def_of(f).and_then(|d| d.pads.get(pad)).map(|p| (f, p.number.clone())));
            match number {
                Some((f, n)) => format!("pad {}.{}", f.designator, n),
                None => "pad ?".into(),
            }
        }
        BoardItem::TrackSeg { track, seg } => match pcb.tracks.get(track) {
            Some(t) => format!("track {track} segment {seg} on {}", layer_of(t.layer)),
            None => format!("track {track} segment {seg}"),
        },
        BoardItem::Via(i) => format!("via {i}"),
        BoardItem::Arc(i) => match pcb.arcs.get(i) {
            Some(a) => format!("arc {i} on {}", layer_of(a.layer)),
            None => format!("arc {i}"),
        },
        BoardItem::Fill(i) => match pcb.fills.get(i) {
            Some(f) => format!("fill {i} on {}", layer_of(f.layer)),
            None => format!("fill {i}"),
        },
        BoardItem::Region(i) => match pcb.regions.get(i) {
            Some(r) => format!("region {i} on {}", layer_of(r.layer)),
            None => format!("region {i}"),
        },
        other => format!("{other:?}"),
    }
}

/// Net name for the MCP output: null for no net.
fn net_name(pcb: &Pcb, id: NetId) -> Value {
    pcb.net(id).map_or(Value::Null, |n| Value::String(n.name.clone()))
}

impl WorkbenchApp {
    /// The PCB a connectivity tool works on: the named one, else the open PCB, else the first PCB.
    fn conn_doc(&self, a: &Value) -> Result<u64, String> {
        let is_pcb = |id: u64| find_doc(&self.ws, id).is_some_and(|d| matches!(d.kind, DocKind::Pcb(_)));
        let q = a.get("document").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        if let Some(q) = q {
            let all: Vec<&Document> = self.ws.projects.iter().flat_map(|p| p.docs.iter()).collect();
            let found = all
                .iter()
                .find(|d| d.name.eq_ignore_ascii_case(q) || d.id.to_string() == q)
                .or_else(|| all.iter().find(|d| stem(&d.name).eq_ignore_ascii_case(q) && matches!(d.kind, DocKind::Pcb(_))))
                .ok_or_else(|| format!("No document called '{q}'. Call get_workspace to see the names."))?;
            if !matches!(found.kind, DocKind::Pcb(_)) {
                return Err(format!("{} is not a PCB", found.name));
            }
            return Ok(found.id);
        }
        if let Some(id) = self.active.filter(|&id| is_pcb(id)) {
            return Ok(id);
        }
        self.ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| matches!(d.kind, DocKind::Pcb(_)))
            .map(|d| d.id)
            .ok_or_else(|| "There is no PCB in the workspace yet; create one with create_document".to_string())
    }

    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_conn(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        if !matches!(tool, "get_connectivity" | "get_ratsnest" | "get_unrouted" | "get_shorts") {
            return None;
        }
        Some(self.conn_call(tool, a))
    }

    fn conn_call(&self, tool: &str, a: &Value) -> Result<Value, String> {
        let id = self.conn_doc(a)?;
        let d = find_doc(&self.ws, id).ok_or("Document vanished")?;
        let DocKind::Pcb(pcb) = &d.kind else { return Err("Not a PCB".into()) };
        let conn = connectivity::analyze(pcb);
        let mut out = json!({"document": d.name});
        match tool {
            "get_connectivity" => {
                let clusters: Vec<Value> = conn
                    .clusters
                    .iter()
                    .enumerate()
                    .map(|(i, c)| {
                        json!({
                            "index": i,
                            "items": c.items.iter().map(|&it| item_text(pcb, it)).collect::<Vec<_>>(),
                            "nets": c.nets.iter().map(|&n| net_name(pcb, n)).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                out["cluster_count"] = json!(clusters.len());
                out["clusters"] = Value::Array(clusters);
            }
            "get_ratsnest" => {
                let lines = connectivity::ratsnest(pcb, &conn);
                let rows: Vec<Value> = lines
                    .iter()
                    .map(|l: &RatLine| {
                        let (a, b) = (l.a, l.b);
                        let len = (((a[0].mm64() - b[0].mm64()).powi(2)) + ((a[1].mm64() - b[1].mm64()).powi(2))).sqrt();
                        json!({"net": net_name(pcb, l.net), "from": mm_point(a), "to": mm_point(b), "length_mm": r3(len)})
                    })
                    .collect();
                out["units"] = json!("mm from the board's top-left corner; x right, y down");
                out["lines"] = Value::Array(rows);
            }
            "get_unrouted" => {
                let nets: Vec<Value> = connectivity::unrouted(pcb, &conn)
                    .iter()
                    .map(|&(n, missing)| json!({"net": net_name(pcb, n), "missing": missing, "clusters": missing + 1}))
                    .collect();
                out["nets"] = Value::Array(nets);
            }
            _ => {
                let shorts: Vec<Value> = connectivity::shorts(pcb, &conn)
                    .iter()
                    .map(|s| {
                        json!({
                            "nets": [net_name(pcb, s.nets.0), net_name(pcb, s.nets.1)],
                            "a": item_text(pcb, s.a),
                            "b": item_text(pcb, s.b),
                            "at": mm_point(s.at),
                        })
                    })
                    .collect();
                out["shorts"] = Value::Array(shorts);
            }
        }
        // Dead copper (pour islands touching nothing of their net) is listed with the connectivity and unrouted reports.
        if matches!(tool, "get_connectivity" | "get_unrouted") {
            let dead: Vec<Value> = conn_pours::dead_copper(pcb, &conn)
                .iter()
                .map(|d| json!({"net": net_name(pcb, d.net), "layer": d.layer.name(), "at": mm_point(d.at), "area_mm2": r3(d.area_mm2), "islands": d.islands.len()}))
                .collect();
            out["dead_copper"] = Value::Array(dead);
        }
        Ok(out)
    }
}
