//! MCP tools for the design rule check of a PCB (run_drc, clear_violations, drc_report), and
//! the app-side runs shared with Tools > Design Rule Check and Browse Violations.

use super::*;
#[cfg(test)]
use crate::drc::Severity;
use crate::drc::{DrcOptions, Violation};
use crate::pcb::drc_view;
use serde_json::{json, Value};

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "run_drc",
            "description": "Run the design rule check on a PCB. Returns the violations (rule, severity, message, x and y in mm, layer, items as text) and the counts by rule. The violations replace the stored ones, so they show as markers in the PCB editor, and the results go to the DRC tab of the Messages panel. With 'only', just the named rule kinds run and the legacy checks are skipped.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                    "only": {"type": "array", "items": {"type": "string"}, "description": "Rule kinds to run (e.g. Clearance); empty or missing = all"},
                    "max": {"type": "integer", "minimum": 0, "description": "Stop after this many violations (0 or missing = no limit)"}
                },
                "required": []
            }
        }),
        json!({
            "name": "clear_violations",
            "description": "Remove the stored design rule violations of a PCB (its markers disappear from the editor).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"}
                },
                "required": []
            }
        }),
        json!({
            "name": "drc_report",
            "description": "Write an HTML report of the stored design rule violations of a PCB (summary by rule, then every violation). A relative path is taken from the workspace folder.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type": "string", "description": "PCB file name or id; defaults to the open PCB"},
                    "path": {"type": "string", "description": "Path of the .html file to write"}
                },
                "required": ["path"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_drc(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        match tool {
            "run_drc" => Some(self.mcp_run_drc(a)),
            "clear_violations" => Some(self.mcp_clear_violations(a)),
            "drc_report" => Some(self.mcp_drc_report(a)),
            _ => None,
        }
    }

    fn mcp_run_drc(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let only: Vec<String> = a
            .get("only")
            .and_then(Value::as_array)
            .map(|v| {
                v.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let max = a.get("max").and_then(Value::as_u64).unwrap_or(0) as usize;
        let legacy = only.is_empty();
        self.open_doc(id);
        let n = self.messages.len();
        let opts = DrcOptions { only, max };
        let vs = self.run_board_drc(id, &opts, legacy).ok_or("The document is not a PCB")?;
        let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
        let board = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p,
            _ => return Err("The document is not a PCB".into()),
        };
        Ok(json!({
            "document": name,
            "count": vs.len(),
            "counts_by_rule": counts_json(&vs),
            "violations": vs.iter().map(|v| violation_json(board, v)).collect::<Vec<Value>>(),
            "messages": self.messages_since_drc(n),
        }))
    }

    fn mcp_clear_violations(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let cleared = self.clear_board_violations(id);
        Ok(json!({"cleared": cleared}))
    }

    fn mcp_drc_report(&mut self, a: &Value) -> Result<Value, String> {
        let id = self.mcp_find_doc(a, Some(2))?;
        let given = a
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("'path' is required")?;
        let p = PathBuf::from(given);
        let path = if p.is_absolute() { p } else { self.export_base(id).join(p) };
        let count = self.write_drc_report(id, &path)?;
        Ok(json!({"path": path.display().to_string(), "violations": count}))
    }

    /// Folder for the files a board's checks write: the outputs folder of its project (the Document Path
    /// when the board has no project).
    pub(super) fn export_base(&self, id: u64) -> PathBuf {
        match project_of(&self.ws, id) {
            Some(pi) => self.outjob_folder(pi),
            None => PathBuf::from(&self.prefs.workspace_dir),
        }
    }

    /// Runs the design rule check of PCB `id` (the legacy checks too when `legacy`), shows the results in
    /// the DRC tab of the Messages panel and stores the violations of the rule engine in the board's state. Returns those
    /// violations, or None when `id` is not a PCB.
    pub(super) fn run_board_drc(&mut self, id: u64, opts: &DrcOptions, legacy: bool) -> Option<Vec<Violation>> {
        let (found, violations) = {
            let d = find_doc(&self.ws, id)?;
            let DocKind::Pcb(p) = &d.kind else {
                return None;
            };
            let found = if legacy { pcb::drc(p) } else { vec![] };
            (found, crate::drc::run(p, opts))
        };
        let n = self.post_drc_results(id, &found, &violations);
        let st = self.state(id);
        drc_view::store_violations(&mut st.pcb, violations.clone(), true);
        st.pcb.drc_pending = false;
        st.pcb.drc_gen = st.pcb.edit_gen;
        st.pcb.drc_last_run = Some(std::time::Instant::now());
        self.status = format!("Rule check: {n} violation(s)");
        self.show_drc();
        Some(violations)
    }

    /// Removes the stored violations of PCB `id` (its rows of the DRC tab and its markers). Returns how
    /// many violations there were.
    pub(super) fn clear_board_violations(&mut self, id: u64) -> usize {
        let st = self.state(id);
        let n = st.pcb.violations.len();
        drc_view::clear_entries(&mut st.pcb);
        self.drc_tab.picks.clear();
        n
    }

    /// Writes the HTML report of the stored violations of PCB `id` to `path`. Returns their count.
    pub(super) fn write_drc_report(&self, id: u64, path: &Path) -> Result<usize, String> {
        let d = find_doc(&self.ws, id).ok_or("No such document")?;
        let DocKind::Pcb(p) = &d.kind else {
            return Err("The document is not a PCB".into());
        };
        let vs: Vec<Violation> = self.states.get(&id).map(|s| s.pcb.violations.clone()).unwrap_or_default();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        std::fs::write(path, drc_view::report_html(&d.name, p, &vs)).map_err(|e| e.to_string())?;
        Ok(vs.len())
    }

    /// Hands the results of a full rule check to the DRC tab of the Messages panel (the legacy results are
    /// kept with the board's violations; nothing goes to the general list). Returns the number of violations
    /// (legacy and rule engine).
    pub(super) fn post_drc_results(&mut self, id: u64, legacy: &[(u8, String)], vs: &[Violation]) -> usize {
        self.state(id).pcb.drc_legacy = legacy.to_vec();
        self.drc_tab.picks.clear();
        legacy.len() + vs.len()
    }

    /// Tools > Design Rule Check: starts the checks of the open PCB in the background (cancellable from the
    /// progress window). When they finish, `drc_pump` posts the results and writes `<board>-DRC.html`.
    pub(super) fn drc_with_report(&mut self) {
        let Some(id) = self.active else { return };
        if !matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Pcb(_))) {
            self.status = "Open a PCB document to run the design rule check".into();
            return;
        }
        self.state(id);
        let Some(DocKind::Pcb(p)) = find_doc(&self.ws, id).map(|d| &d.kind) else {
            return;
        };
        let Some(st) = self.states.get_mut(&id) else { return };
        if st.pcb.drc_job.is_some() {
            self.status = "A design rule check is already running".into();
            return;
        }
        drc_view::start_job(p, &mut st.pcb, true, true, std::time::Instant::now());
        self.status = "Checking design rules…".into();
    }

    /// Settles the background rule checks that finished (on every board): stores the violations, posts the
    /// results of a full check to Messages and writes its report, posts a line for a cancelled or lost check.
    /// Keeps the frames coming while a check runs. Called every frame by `update`.
    pub(super) fn drc_pump(&mut self, ctx: &egui::Context) {
        let ids: Vec<u64> = self.states.keys().copied().collect();
        let mut running = false;
        for id in ids {
            let Some(st) = self.states.get_mut(&id) else { continue };
            let Some(done) = drc_view::take_finished(&mut st.pcb) else {
                running |= st.pcb.drc_job.is_some();
                continue;
            };
            let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
            let outcome = drc_view::settle(&mut st.pcb, done);
            match outcome {
                drc_view::Outcome::Stored {
                    full: true,
                    legacy,
                    violations,
                } => {
                    let n = self.post_drc_results(id, &legacy, &violations);
                    self.status = format!("Rule check: {n} violation(s)");
                    self.write_full_drc_report(id, &name);
                    self.show_drc();
                }
                drc_view::Outcome::Stored { full: false, .. } | drc_view::Outcome::Stale => {}
                drc_view::Outcome::Cancelled => {
                    self.add_message(MsgClass::Info, &name, "Rules Check", "Design rule check cancelled".into(), Some(id));
                    self.status = "Design rule check cancelled".into();
                    self.show_messages();
                }
                drc_view::Outcome::Lost { full } => {
                    if full {
                        self.add_message(MsgClass::Error, &name, "Rules Check", "The design rule check did not finish".into(), Some(id));
                        self.show_messages();
                    }
                }
            }
        }
        if running {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Writes `<board>-DRC.html` for the stored violations of PCB `id` and posts the outcome.
    fn write_full_drc_report(&mut self, id: u64, name: &str) {
        let path = self.export_base(id).join(format!("{}-DRC.html", stem(name)));
        let text = match self.write_drc_report(id, &path) {
            Ok(n) => (MsgClass::Info, format!("Report written to {} ({n} violation(s))", path.display())),
            Err(e) => (MsgClass::Error, format!("Could not write the report: {e}")),
        };
        self.add_message(text.0, name, "Rules Check", text.1, Some(id));
    }

    /// Tools > Browse Violations (Shift+V): moves to the next violation of the open PCB (its row is picked in the
    /// DRC tab), zooms onto it and selects its objects.
    pub(super) fn browse_violations(&mut self, forward: bool) {
        let Some(id) = self.active else { return };
        if !matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Pcb(_))) {
            self.status = "Open a PCB document to browse violations".into();
            return;
        }
        let mut out: Option<(usize, usize, String)> = None;
        self.with_pcb(|p, st| {
            let n = st.violations.len();
            let hit = if forward {
                drc_view::next_violation(p, st)
            } else {
                drc_view::prev_violation(p, st)
            };
            if hit.is_some() {
                if let Some(i) = st.violation_index {
                    out = Some((i, n, st.violations[i].message.clone()));
                }
            }
            false
        });
        if let Some((i, _, _)) = out {
            // The row of that violation is picked in the DRC tab.
            self.drc_pick(id, drc_view::DrcEntry::Violation(i));
            self.drc_tab.tab = super::drc_tab::MsgTab::Drc;
        }
        self.status = match out {
            Some((i, n, msg)) => format!("Violation {} of {n}: {msg}", i + 1),
            None => "No violations. Run Design Rule Check first".into(),
        };
    }

    /// The Messages entries posted since index `n`, for the DRC tool results.
    fn messages_since_drc(&self, n: usize) -> Vec<Value> {
        self.messages[n.min(self.messages.len())..]
            .iter()
            .map(|m| {
                let class = match m.class {
                    MsgClass::Error => "error",
                    MsgClass::Warning => "warning",
                    MsgClass::Info => "info",
                };
                json!({"class": class, "text": m.text})
            })
            .collect()
    }
}

/// One violation as a JSON object (positions in mm, items as text).
fn violation_json(pcb: &crate::model::Pcb, v: &Violation) -> Value {
    json!({
        "rule": v.rule,
        "severity": drc_view::severity_name(v.severity),
        "message": v.message,
        "x": v.at[0].mm(),
        "y": v.at[1].mm(),
        "layer": v.layer.map(|l| l.name()),
        "items": v.items.iter().map(|it| drc_view::describe_item(pcb, it)).collect::<Vec<String>>(),
    })
}

/// Counts per rule as a JSON object: {rule: {"errors": n, "warnings": n, "infos": n, "total": n}}.
fn counts_json(vs: &[Violation]) -> Value {
    let mut m = serde_json::Map::new();
    for (rule, (e, w, n)) in drc_view::counts_by_rule(vs) {
        m.insert(rule, json!({"errors": e, "warnings": w, "infos": n, "total": e + w + n}));
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoardItem, Layer, Pcb};
    use crate::units::Nm;

    #[test]
    fn violation_json_has_rule_position_and_items() {
        let pcb = Pcb::default();
        let v = Violation {
            rule: "Clearance".into(),
            severity: Severity::Warning,
            message: "close".into(),
            items: vec![BoardItem::Via(3), BoardItem::Outline],
            at: [Nm::from_mm(1.5), Nm::from_mm(2.0)],
            layer: Some(Layer::Top),
        };
        let j = violation_json(&pcb, &v);
        assert_eq!(j["rule"], "Clearance");
        assert_eq!(j["severity"], "Warning");
        assert_eq!(j["x"], 1.5);
        assert_eq!(j["y"], 2.0);
        assert_eq!(j["items"], json!(["Via #3", "Board outline"]));
    }

    #[test]
    fn counts_json_groups_by_rule() {
        let v = |rule: &str, sev| Violation {
            rule: rule.into(),
            severity: sev,
            message: String::new(),
            items: vec![],
            at: [Nm::ZERO; 2],
            layer: None,
        };
        let j = counts_json(&[v("A", Severity::Error), v("A", Severity::Warning), v("B", Severity::Error)]);
        assert_eq!(j["A"], json!({"errors": 1, "warnings": 1, "infos": 0, "total": 2}));
        assert_eq!(j["B"]["total"], 1);
    }

    #[test]
    fn tool_schemas_are_named_and_unique() {
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(names, ["run_drc", "clear_violations", "drc_report"]);
    }
}
