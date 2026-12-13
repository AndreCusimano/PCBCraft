//! MCP tool for the live schematic <-> board sync: `live_sync_status`. The sync is always on.
#![allow(unreachable_code, clippy::match_single_binding)]

use super::*;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![json!({
        "name": "live_sync_status",
        "description": "Whether schematic and board are kept in sync automatically (parts added or removed on one side appear on the other), the number of sync steps done and the latest changes it made.",
        "inputSchema": {"type": "object", "properties": {}, "required": []}
    })]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_ulivesync(&mut self, tool: &str, _a: &Value) -> Option<Result<Value, String>> {
        Some(match tool {
            "live_sync_status" => Ok(json!({"enabled": true, "steps": self.live.steps, "recent": self.live.log})),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_footprints(app: &WorkbenchApp) -> Vec<Footprint> {
        match find_doc(&app.ws, 2) {
            Some(Document { kind: DocKind::Pcb(b), .. }) => b.footprints.clone(),
            _ => vec![],
        }
    }

    fn sheet_parts(app: &WorkbenchApp) -> Vec<Part> {
        match find_doc(&app.ws, 1) {
            Some(Document { kind: DocKind::Sheet(s), .. }) => s.parts.clone(),
            _ => vec![],
        }
    }

    fn started() -> (WorkbenchApp, egui::Context) {
        let ctx = egui::Context::default();
        let mut app = WorkbenchApp::new_headless_demo();
        app.open_doc(1);
        app.open_doc(2);
        app.live_sync_tick(&ctx); // baseline
        (app, ctx)
    }

    #[test]
    fn part_added_on_the_schematic_appears_on_the_board() {
        let (mut app, ctx) = started();
        let n = board_footprints(&app).len();
        app.mcp_call(
            "place_part",
            &json!({"document": "DemoBoard.SchDoc", "symbol": "Resistor", "x": 600, "y": 400, "designator": "R99", "value": "4k7"}),
        )
        .unwrap();
        app.live_sync_tick(&ctx);
        let fps = board_footprints(&app);
        assert_eq!(fps.len(), n + 1);
        let f = fps.iter().find(|f| f.designator == "R99").expect("footprint R99");
        assert_ne!(f.sch_uid, 0);
        assert_eq!(f.comment, "4k7");
        assert!(app.live.steps >= 1);
        // The board step is undoable on its own.
        assert!(!app.states[&2].pcb.undo.is_empty());
    }

    #[test]
    fn part_deleted_on_the_schematic_removes_its_footprint() {
        let (mut app, ctx) = started();
        let uid = sheet_parts(&app).iter().find(|p| p.designator == "R1").map(|p| p.uid).expect("R1");
        assert!(board_footprints(&app).iter().any(|f| f.designator == "R1"));
        app.mcp_edit_sheet(1, |s| {
            s.parts.retain(|p| p.uid != uid);
            Ok(json!({}))
        })
        .unwrap();
        app.live_sync_tick(&ctx);
        assert!(!board_footprints(&app).iter().any(|f| f.designator == "R1"));
    }

    #[test]
    fn footprint_added_on_the_board_gets_a_part_and_deleting_it_removes_it() {
        let (mut app, ctx) = started();
        let parts = sheet_parts(&app).len();
        let fp_name = board_footprints(&app)
            .iter()
            .find(|f| f.designator == "R1")
            .map(|f| f.footprint.clone())
            .expect("R1");
        app.mcp_call(
            "place_footprint",
            &json!({"document": "DemoBoard.PcbDoc", "footprint": fp_name, "x": 30, "y": 30, "designator": "RX1"}),
        )
        .unwrap();
        app.live_sync_tick(&ctx);
        let parts_now = sheet_parts(&app);
        assert_eq!(parts_now.len(), parts + 1);
        let part = parts_now.iter().find(|p| p.designator == "RX1").expect("part RX1");
        let fp = board_footprints(&app).into_iter().find(|f| f.designator == "RX1").unwrap();
        assert_eq!(fp.sch_uid, part.uid);
        assert!(!app.states[&1].sheet.undo.is_empty());
        // Delete the footprint: the part goes.
        app.mcp_edit_pcb(2, |b| {
            b.footprints.retain(|f| f.designator != "RX1");
            Ok(json!({}))
        })
        .unwrap();
        app.live_sync_tick(&ctx);
        assert_eq!(sheet_parts(&app).len(), parts);
    }

    #[test]
    fn sync_does_not_loop() {
        let (mut app, ctx) = started();
        app.mcp_call(
            "place_part",
            &json!({"document": "DemoBoard.SchDoc", "symbol": "Resistor", "x": 600, "y": 400, "designator": "R99"}),
        )
        .unwrap();
        app.live_sync_tick(&ctx);
        let (steps, sj, pj) = (
            app.live.steps,
            serde_json::to_string(&sheet_parts(&app)).unwrap(),
            serde_json::to_string(&board_footprints(&app)).unwrap(),
        );
        app.live_sync_tick(&ctx);
        app.live_sync_tick(&ctx);
        assert_eq!(app.live.steps, steps);
        assert_eq!(serde_json::to_string(&sheet_parts(&app)).unwrap(), sj);
        assert_eq!(serde_json::to_string(&board_footprints(&app)).unwrap(), pj);
    }

    #[test]
    fn an_old_preferences_file_with_sync_off_still_syncs() {
        let (mut app, ctx) = started();
        // A prefs.json saved before the sync was always on: "live_sync": false is read and ignored.
        app.prefs = serde_json::from_str(r#"{"live_sync": false}"#).unwrap();
        let n = board_footprints(&app).len();
        app.mcp_call(
            "place_part",
            &json!({"document": "DemoBoard.SchDoc", "symbol": "Resistor", "x": 600, "y": 400, "designator": "R99"}),
        )
        .unwrap();
        app.live_sync_tick(&ctx);
        app.live_sync_tick(&ctx);
        assert!(board_footprints(&app).len() > n);
        let st = app.call_ulivesync("live_sync_status", &json!({})).unwrap().unwrap();
        assert_eq!(st["enabled"], true);
    }
}
