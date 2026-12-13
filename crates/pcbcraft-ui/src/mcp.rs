//! MCP (Model Context Protocol) connection, so an AI assistant can work with the app.
//!
//! The running app listens on 127.0.0.1 only (MCP "Streamable HTTP", JSON responses).
//! Tool calls are handed to the UI thread, which owns the workspace, and the answer
//! comes back through a channel. `pcbcraft --mcp` is a small stdio bridge for
//! assistants that start programs: it forwards each JSON-RPC line to the running app,
//! starting the app first when it isn't open.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_PORT: u16 = 47810;
const PROTOCOL: &str = "2025-06-18";
const SUPPORTED: [&str; 4] = ["2025-06-18", "2025-03-26", "2024-11-05", "2025-11-25"];
const CALL_TIMEOUT: Duration = Duration::from_secs(20);

/// One tool call waiting for the UI thread.
pub struct McpCall {
    pub tool: String,
    pub args: Value,
    pub reply: mpsc::Sender<Result<Value, String>>,
}

pub struct McpServer {
    pub port: u16,
    pub calls: mpsc::Receiver<McpCall>,
    stop: Arc<AtomicBool>,
    hits: Arc<Mutex<Vec<Instant>>>,
}

impl McpServer {
    /// Tool calls in the last minute.
    pub fn recent(&self) -> usize {
        let mut h = self.hits.lock().unwrap();
        h.retain(|t| t.elapsed() < Duration::from_secs(60));
        h.len()
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Starts listening. `wake` is called after each queued call so the UI thread runs it.
pub fn start(port: u16, wake: impl Fn() + Send + Sync + 'static) -> Result<McpServer, String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("Couldn't open local port {port}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel::<McpCall>();
    let stop = Arc::new(AtomicBool::new(false));
    let hits = Arc::new(Mutex::new(vec![]));
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
    {
        let stop = stop.clone();
        let hits = hits.clone();
        std::thread::Builder::new()
            .name("mcp-listener".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let (tx, wake, hits, stop) = (tx.clone(), wake.clone(), hits.clone(), stop.clone());
                            let _ = std::thread::Builder::new()
                                .name("mcp-conn".into())
                                .spawn(move || serve(stream, tx, wake, hits, stop));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(40)),
                        Err(_) => std::thread::sleep(Duration::from_millis(200)),
                    }
                }
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(McpServer { port, calls: rx, stop, hits })
}

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(r: &mut BufReader<TcpStream>) -> Option<Request> {
    let mut line = String::new();
    if r.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).ok()? == 0 {
            return None;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > 16 * 1024 * 1024 {
        return None;
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    Some(Request { method, path, headers, body })
}

fn respond(s: &mut TcpStream, status: &str, ctype: &str, body: &str, extra: &str) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{extra}Connection: keep-alive\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes())?;
    s.write_all(body.as_bytes())?;
    s.flush()
}

/// Only pages served from this computer may talk to the app (DNS-rebinding protection).
fn origin_ok(h: &HashMap<String, String>) -> bool {
    match h.get("origin") {
        None => true,
        Some(o) => {
            let o = o.to_ascii_lowercase();
            o == "null"
                || ["http://localhost", "http://127.0.0.1", "https://localhost", "https://127.0.0.1"]
                    .iter()
                    .any(|p| o == *p || o.starts_with(&format!("{p}:")))
        }
    }
}

fn serve(stream: TcpStream, tx: mpsc::Sender<McpCall>, wake: Arc<dyn Fn() + Send + Sync>, hits: Arc<Mutex<Vec<Instant>>>, stop: Arc<AtomicBool>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let Ok(mut out) = stream.try_clone() else { return };
    let mut r = BufReader::new(stream);
    while !stop.load(Ordering::SeqCst) {
        let Some(req) = read_request(&mut r) else { break };
        let path = req.path.split('?').next().unwrap_or("");
        let res = if !origin_ok(&req.headers) {
            respond(&mut out, "403 Forbidden", "text/plain", "Forbidden origin", "")
        } else if path != "/mcp" && path != "/" {
            respond(&mut out, "404 Not Found", "text/plain", "Use /mcp", "")
        } else if req.method == "GET" && path == "/" {
            respond(&mut out, "200 OK", "text/plain", "PCBCraft MCP server. POST JSON-RPC to /mcp.", "")
        } else if req.method != "POST" {
            respond(&mut out, "405 Method Not Allowed", "text/plain", "", "Allow: POST\r\n")
        } else {
            let reply = match serde_json::from_slice::<Value>(&req.body) {
                Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("Parse error: {e}")}})),
                Ok(Value::Array(batch)) => {
                    let out: Vec<Value> = batch.iter().filter_map(|m| handle(m, &tx, &wake, &hits)).collect();
                    if out.is_empty() {
                        None
                    } else {
                        Some(Value::Array(out))
                    }
                }
                Ok(m) => handle(&m, &tx, &wake, &hits),
            };
            match reply {
                None => respond(&mut out, "202 Accepted", "application/json", "", ""),
                Some(v) => respond(&mut out, "200 OK", "application/json", &v.to_string(), ""),
            }
        };
        if res.is_err() {
            break;
        }
    }
    let _ = out.shutdown(Shutdown::Both);
}

/// Answers one JSON-RPC message; None for notifications.
fn handle(m: &Value, tx: &mpsc::Sender<McpCall>, wake: &Arc<dyn Fn() + Send + Sync>, hits: &Arc<Mutex<Vec<Instant>>>) -> Option<Value> {
    let id = m.get("id").cloned();
    let method = m.get("method").and_then(Value::as_str).unwrap_or("");
    let id = id?; // notifications (initialized, cancelled, ...) need no answer
    let ok = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
    let err = |code: i64, msg: String| json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}});
    let params = m.get("params").cloned().unwrap_or(json!({}));
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL);
            let version = if SUPPORTED.contains(&asked) { asked } else { PROTOCOL };
            ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "pcbcraft", "title": "PCBCraft", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            if !tools().iter().any(|t| t["name"] == name.as_str()) {
                return Some(err(-32602, format!("Unknown tool: {name}")));
            }
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            hits.lock().unwrap().push(Instant::now());
            let (rtx, rrx) = mpsc::channel();
            if tx.send(McpCall { tool: name, args, reply: rtx }).is_err() {
                return Some(err(-32603, "The app is closing".into()));
            }
            wake();
            let outcome = rrx
                .recv_timeout(CALL_TIMEOUT)
                .unwrap_or_else(|_| Err("The app window didn't answer in time. Make sure it is open and not minimized, then try again.".into()));
            match outcome {
                Ok(v) => {
                    let mut r = json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()}], "isError": false});
                    if v.is_object() {
                        r["structuredContent"] = v;
                    }
                    ok(r)
                }
                Err(e) => ok(json!({"content": [{"type": "text", "text": e}], "isError": true})),
            }
        }
        "resources/list" => ok(json!({"resources": []})),
        "prompts/list" => ok(json!({"prompts": []})),
        _ => err(-32601, format!("Method not found: {method}")),
    })
}

const INSTRUCTIONS: &str = "PCBCraft is an electronics design app (projects, schematics, PCB layout, BOM, a local component library). \
Schematic coordinates are stored sheet units (x to the right, y downwards): 10 sheet units = 1 U, and 1 U is the template's unit_mm (2.54 mm = 100 mil by default; a template with another U scales the content, not the paper). Parts snap well to multiples of 10. The grid and snap start at the template's grid_origin (top-left by default). \
PCB coordinates are millimetres from the board's top-left corner. Documents can be named by file name (e.g. DemoBoard.SchDoc) or id; \
when omitted, the open document of the right type is used. Call get_workspace first. Edits are visible live in the app and can be undone.";

fn s(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}
fn n(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}

/// Tool definitions (name, description, input schema).
pub fn tools() -> Vec<Value> {
    let doc = s("Document file name or id; defaults to the open document of the right type");
    let project = s("Project name (e.g. DemoBoard.PrjPcb); defaults to the open project");
    let points = json!({"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "minItems": 2, "description": "List of [x, y] points"});
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    vec![
        t("get_workspace", "List the projects and documents in the workspace, which document is open, and where files are saved.", json!({}), &[]),
        t("open_document", "Open a document in the app (makes it the active tab).", json!({"document": doc}), &["document"]),
        t("create_project", "Create a new empty PCB project.", json!({"name": s("Project name, e.g. Amplifier.PrjPcb")}), &["name"]),
        t(
            "create_document",
            "Add a new document to a project and open it.",
            json!({"project": project, "type": {"type": "string", "enum": ["schematic", "pcb", "bom", "script", "stackup", "rules", "library", "variants", "outjob", "drawing", "assembly"]}}),
            &["type"],
        ),
        t("get_schematic", "Read a schematic: parts (with pin positions), wires, net labels and sheet size.", json!({"document": doc}), &[]),
        t(
            "place_part",
            "Place a part on a schematic. Use library_component for a part from the local library, or symbol for a generic one (Resistor, Capacitor, Inductor, Diode, Integrated Circuit, Power Port, Ground Port, Sheet Port).",
            json!({"document": doc, "library_component": s("Name of a local library component"), "symbol": s("Generic symbol name"),
                   "x": n("Sheet units"), "y": n("Sheet units"), "rotation": n("Quarter turns 0-3 (or degrees 90/180/270)"),
                   "designator": s("e.g. R5; automatic when omitted"), "value": s("Comment/value, or the net name for power objects"), "description": s("Free text"),
                   "mirror_x": {"type": "boolean", "description": "Mirror left-right (alias: mirror)"}, "mirror_y": {"type": "boolean", "description": "Mirror top-bottom"}}),
            &["x", "y"],
        ),
        t("add_wire", "Draw a wire through the given points on a schematic.", json!({"document": doc, "points": points.clone()}), &["points"]),
        t("add_net_label", "Place a net label on a schematic.", json!({"document": doc, "x": n("Sheet units"), "y": n("Sheet units"), "text": s("Net name")}), &["x", "y", "text"]),
        t(
            "edit_part",
            "Change a schematic part found by designator.",
            json!({"document": doc, "designator": s("Current designator"), "new_designator": s(""), "value": s(""), "description": s(""), "x": n(""), "y": n(""), "rotation": n(""), "mirror_x": {"type": "boolean", "description": "Mirror left-right on the symbol's own frame"}, "mirror_y": {"type": "boolean", "description": "Mirror top-bottom on the symbol's own frame"}}),
            &["designator"],
        ),
        t("delete_part", "Delete a part (schematic) or component (PCB) by designator.", json!({"document": doc, "designator": s("")}), &["designator"]),
        t("annotate_schematic", "Give every part on a schematic a unique designator.", json!({"document": doc}), &[]),
        t("get_pcb", "Read a PCB: board size, components (with pad positions), tracks, vias and texts.", json!({"document": doc}), &[]),
        t(
            "place_footprint",
            "Place a component on a PCB, from the local library (library_component) or by footprint name (RES-0603, CAP-0603, LED-0805, DIP-8, HDR-1x4, KEY-SWITCH, HOLE-3.2).",
            json!({"document": doc, "library_component": s(""), "footprint": s(""), "x": n("mm"), "y": n("mm"), "rotation": n("Degrees, clockwise on screen in the top view (or quarter_turns 0-3)"), "quarter_turns": n("0-3, optional alternative to rotation"),
                   "bottom": {"type": "boolean"}, "designator": s(""), "comment": s("")}),
            &["x", "y"],
        ),
        t(
            "move_footprint",
            "Move, rotate or flip a PCB component found by designator.",
            json!({"document": doc, "designator": s(""), "x": n("mm"), "y": n("mm"), "rotation": n("Degrees, clockwise on screen in the top view (or quarter_turns 0-3)"), "quarter_turns": n("0-3, optional alternative to rotation"), "bottom": {"type": "boolean"}}),
            &["designator"],
        ),
        t(
            "add_track",
            "Route a copper track through points on a PCB.",
            json!({"document": doc, "layer": {"type": "string", "enum": ["Top Layer", "Bottom Layer"]}, "width": n("mm"), "points": points}),
            &["points"],
        ),
        t(
            "place_arc",
            "Place a copper (or other layer) arc on a PCB: centre, radius, start and end angle in degrees (counter-clockwise from +x, y down), width in mm.",
            json!({"document": doc, "layer": s("Layer name, e.g. Top Layer"), "x": n("mm"), "y": n("mm"), "radius": n("mm"), "start_angle": n("degrees"), "end_angle": n("degrees"), "width": n("mm")}),
            &["x", "y", "radius", "start_angle", "end_angle"],
        ),
        t(
            "place_fill",
            "Place a solid rectangle (fill) on a PCB from two opposite corners, optionally turned about its centre.",
            json!({"document": doc, "layer": s("Layer name, e.g. Top Layer"), "x1": n("mm"), "y1": n("mm"), "x2": n("mm"), "y2": n("mm"), "rotation": n("degrees")}),
            &["x1", "y1", "x2", "y2"],
        ),
        t(
            "place_region",
            "Place a solid polygon (solid region) on a PCB from its corners, at least three points.",
            json!({"document": doc, "layer": s("Layer name, e.g. Top Layer"), "points": points}),
            &["points"],
        ),
        t("add_via", "Place a via on a PCB.", json!({"document": doc, "x": n("mm"), "y": n("mm"), "diameter": n("mm"), "hole": n("mm")}), &["x", "y"]),
        t("add_net", "Add a net (electrical connection) to a PCB. Net names are case-sensitive.", json!({"document": doc, "name": s(""), "class": s("Net class name; default Default")}), &["name"]),
        t("rename_net", "Rename a net on a PCB.", json!({"document": doc, "name": s("Current net name"), "new_name": s("New net name")}), &["name", "new_name"]),
        t("remove_net", "Delete a net from a PCB; its tracks, vias and pads become unconnected.", json!({"document": doc, "name": s("")}), &["name"]),
        t(
            "set_net",
            "Assign a net to one track, one via, or one component pad of a PCB. Give exactly one target. Track and via indexes are the ones get_pcb lists.",
            json!({"document": doc, "net": s("Net name; \"\" for no net"), "track": {"type": "integer", "description": "Track index from get_pcb"},
                   "via": {"type": "integer", "description": "Via index from get_pcb"}, "footprint": s("Component designator, e.g. R1"), "pad": s("Pad number, e.g. \"1\"")}),
            &["net"],
        ),
        t(
            "add_net_class",
            "Add a net class to a PCB: the track width, clearance and via size its nets use by default. Values in mm.",
            json!({"document": doc, "name": s(""), "track_width": n("mm"), "clearance": n("mm"), "via_diameter": n("mm"), "via_hole": n("mm")}),
            &["name", "track_width", "clearance", "via_diameter", "via_hole"],
        ),
        t("set_board_size", "Change the board outline size. Turns a polygon board back into a rectangle of this size.", json!({"document": doc, "width": n("mm"), "height": n("mm")}), &["width", "height"]),
        t(
            "set_board_outline",
            "Redefine the board shape as a closed polygon (mm, board coordinates, origin top-left, y down). Corners must be at x and y >= 0 and the edges must not cross. Board width and height become the polygon's extent.",
            json!({"document": doc, "points": points}),
            &["points"],
        ),
        t("reset_board_outline", "Turn the board shape back into a rectangle of its current width and height.", json!({"document": doc}), &[]),
        t(
            "set_stackup_copper_layers",
            "Rebuild a PCB's stackup with 2, 4, 6 or 8 copper layers (1.6 mm board). Copper layers are Top, Mid-Layers and Bottom. Replaces the stackup and its material and Dk values.",
            json!({"document": doc, "count": {"type": "integer", "enum": [2, 4, 6, 8], "description": "Number of copper layers"}}),
            &["count"],
        ),
        t("validate_project", "Check a project's schematics for errors and return the messages.", json!({"project": project}), &[]),
        t("update_pcb_from_schematic", "Send schematic parts that are missing on the board to the project's PCB.", json!({"project": project}), &[]),
        t("get_messages", "Latest entries of the Messages panel.", json!({"limit": n("How many, default 50")}), &[]),
        t("list_library_components", "List or search the local component library.", json!({"search": s("Text to look for"), "category": s("All, Resistors, Capacitors, Diodes, ICs, Connectors, Mechanical")}), &[]),
        t(
            "save_library_component",
            "Create or update a component in the local library (saved on this computer).",
            json!({"name": s(""), "description": s(""), "symbol": s("Resistor, Capacitor, Inductor, Diode, Integrated Circuit, or empty for board-only parts"),
                   "footprint": s("RES-0603, CAP-0603, LED-0805, DIP-8, HDR-1x4, KEY-SWITCH, HOLE-3.2"), "value": s(""),
                   "parameters": {"type": "object", "additionalProperties": {"type": "string"}, "description": "Extra parameters, e.g. {\"Tolerance\": \"1%\"}"}}),
            &["name", "footprint"],
        ),
        t("delete_library_component", "Remove a component from the local library.", json!({"name": s("")}), &["name"]),
        t("save_workspace", "Save the workspace to disk (to its current file, or to path).", json!({"path": s("Optional .dws file path")}), &[]),
        t("undo", "Undo the last change on a schematic or PCB.", json!({"document": doc}), &[]),
    ]
    .into_iter()
    .chain(crate::pcb::mcp_tools())
    .chain(crate::app::ext_tools())
    .collect()
}

/// (name, description) of every tool, for the MCP window.
pub fn tool_summaries() -> Vec<(String, String)> {
    tools()
        .iter()
        .map(|t| {
            (
                t["name"].as_str().unwrap_or("").to_string(),
                t["description"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

// ---------------------------------------------------------------- stdio bridge

/// POSTs one message to the running app. Ok(None) for "accepted, no reply".
fn post(port: u16, body: &str) -> std::io::Result<Option<String>> {
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2))?;
    s.set_read_timeout(Some(CALL_TIMEOUT + Duration::from_secs(5)))?;
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes())?;
    let mut r = BufReader::new(s);
    let mut status = String::new();
    r.read_line(&mut status)?;
    let mut len = None;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse::<usize>().ok();
            }
        }
    }
    let mut body = vec![0; len.unwrap_or(0)];
    r.read_exact(&mut body)?;
    let text = String::from_utf8_lossy(&body).to_string();
    Ok(if text.trim().is_empty() { None } else { Some(text) })
}

/// `--mcp`: reads JSON-RPC lines on stdin, forwards them to the app, writes answers to stdout.
pub fn run_stdio_bridge(port: u16) -> i32 {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    let mut launched = false;
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let id = serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("id").cloned());
        let mut answer = post(port, &line);
        if answer.is_err() {
            // The app isn't running yet: start it with the connection on, then retry.
            if !launched {
                launched = true;
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe)
                        .arg("--mcp-on")
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                }
            }
            let t0 = Instant::now();
            while answer.is_err() && t0.elapsed() < Duration::from_secs(25) {
                std::thread::sleep(Duration::from_millis(300));
                answer = post(port, &line);
            }
        }
        let out = match answer {
            Ok(Some(text)) => Some(text),
            Ok(None) => None,
            Err(e) => id.map(|id| {
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": format!("PCBCraft isn't reachable on port {port}: {e}. Open the app and check Tools > MCP Server.")}}).to_string()
            }),
        };
        if let Some(text) = out {
            // One message per line, as stdio MCP expects.
            let one_line = text.replace(['\n', '\r'], "");
            if writeln!(stdout, "{one_line}").is_err() || stdout.flush().is_err() {
                break;
            }
        }
    }
    0
}
