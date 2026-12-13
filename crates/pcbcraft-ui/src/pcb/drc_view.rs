//! Design rule violations in the board editor: the online check after edits (debounced), the
//! violation markers and item highlights in the 2D view, browsing through the violations, and the
//! HTML report.

use super::draw2d::{pad_outline_mm, VIA_HOLE};
use super::geom::fx;
use super::{PView, PcbSel, PcbState};
use crate::drc::{self, DrcOptions, Severity, Violation};
use crate::model::{BoardItem, Pcb};
use crate::sheet::p2;
use crate::units::{pt_mm, Pt};
use eframe::egui::{self, vec2, Color32, Painter, Rect, Shape, Stroke};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Least time between two online runs of the rule check (the edits in between are checked by the next run).
pub const DRC_DEBOUNCE: Duration = Duration::from_millis(300);

/// A check that has run this long shows the progress window with a Cancel button.
pub const PROGRESS_AFTER: Duration = Duration::from_millis(500);

/// A rule check running on a snapshot of the board in a worker thread. At most one per board.
pub struct DrcJob {
    /// The board's `edit_gen` the snapshot was taken at.
    pub gen: u64,
    /// Tools > Design Rule Check: also the legacy checks; the results are posted to Messages and written
    /// to the report. An online run (`false`) only updates the markers.
    pub full: bool,
    pub started: Instant,
    /// Set to stop the run (the progress window's Cancel, or an online run that an edit made stale).
    pub cancel: Arc<AtomicBool>,
    /// Set by the progress window's Cancel button (the run then posts a message).
    pub user_cancelled: bool,
    rx: Receiver<JobResult>,
}

/// What a worker sends back. `violations` is None when the run was cancelled.
pub struct JobResult {
    pub legacy: Vec<(u8, String)>,
    pub violations: Option<Vec<Violation>>,
}

/// A job taken out of its board, with the flags it had. `result` is None when the worker ended without
/// a result (a cancelled run, or a worker that could not start or panicked).
pub struct Completed {
    pub gen: u64,
    pub full: bool,
    pub user_cancelled: bool,
    pub result: Option<JobResult>,
}

/// What became of a finished job (see `settle`).
pub enum Outcome {
    /// The violations were stored in the board's state (with the legacy results of a full check).
    Stored {
        full: bool,
        legacy: Vec<(u8, String)>,
        violations: Vec<Violation>,
    },
    /// An online run for an older `edit_gen`: discarded, the board is checked again later.
    Stale,
    /// The user cancelled it: nothing stored.
    Cancelled,
    /// The worker ended without a result (not by the user).
    Lost { full: bool },
}

/// Starts a rule check of `pcb` in a worker thread: a clone of the board, the `edit_gen` it was taken at,
/// and a cancel flag. `full` runs the legacy checks too (Tools > Design Rule Check).
pub fn start_job(pcb: &Pcb, st: &mut PcbState, full: bool, legacy: bool, now: Instant) {
    let snapshot = pcb.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let flag = cancel.clone();
    let _ = std::thread::Builder::new().name("pcbcraft-drc".into()).spawn(move || {
        let legacy_found = if legacy { crate::pcb::drc(&snapshot) } else { vec![] };
        let violations = drc::run_cancellable(&snapshot, &DrcOptions::default(), &flag);
        let _ = tx.send(JobResult {
            legacy: legacy_found,
            violations,
        });
    });
    st.drc_job = Some(DrcJob {
        gen: st.edit_gen,
        full,
        started: now,
        cancel,
        user_cancelled: false,
        rx,
    });
    st.drc_last_run = Some(now);
}

/// Takes the finished job of a board out of it, if it has finished (never waits).
pub fn take_finished(st: &mut PcbState) -> Option<Completed> {
    let res = match st.drc_job.as_ref()?.rx.try_recv() {
        Ok(r) => Some(r),
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => None,
    };
    let job = st.drc_job.take()?;
    Some(Completed {
        gen: job.gen,
        full: job.full,
        user_cancelled: job.user_cancelled,
        result: res,
    })
}

/// Stores the outcome of a finished job in the board's state. A result whose `gen` is not the board's
/// current `edit_gen` is discarded (an online run; a full check keeps its results). `drc_gen` records
/// the generation the stored violations belong to, so a board that changed since is checked again.
pub fn settle(st: &mut PcbState, done: Completed) -> Outcome {
    let full = done.full;
    let Some(res) = done.result else {
        return if done.user_cancelled { Outcome::Cancelled } else { Outcome::Lost { full } };
    };
    let Some(violations) = res.violations else {
        return if done.user_cancelled { Outcome::Cancelled } else { Outcome::Lost { full } };
    };
    if !full && done.gen != st.edit_gen {
        st.drc_pending = true;
        return Outcome::Stale;
    }
    let violations = store_violations(st, violations, full);
    if full {
        st.drc_legacy = res.legacy.clone();
    }
    st.drc_gen = done.gen;
    st.drc_pending = st.edit_gen != done.gen;
    Outcome::Stored {
        full,
        legacy: res.legacy,
        violations,
    }
}

/// Stores the violations of a finished check as the board's markers. A full check (Tools > Design Rule Check)
/// forgets the rows removed from the DRC tab; a Live DRC run leaves out the removed ones that are unchanged.
/// Returns what was stored.
pub fn store_violations(st: &mut PcbState, found: Vec<Violation>, full: bool) -> Vec<Violation> {
    if full {
        st.drc_dismissed.clear();
    }
    // Removed rows that the check no longer finds are forgotten: they come back when they happen again.
    st.drc_dismissed.retain(|d| found.contains(d));
    let kept: Vec<Violation> = found.into_iter().filter(|v| !st.drc_dismissed.contains(v)).collect();
    st.violations = kept.clone();
    st.violation_index = None;
    kept
}

/// Stops an online run that an edit made stale (it is dropped; its result would be discarded anyway).
fn cancel_superseded_online(st: &mut PcbState) {
    if let Some(job) = st.drc_job.take() {
        job.cancel.store(true, Ordering::Relaxed);
    }
}

/// Radius of a marker in screen pixels: markers keep this size at every zoom level.
const MARKER_R: f32 = 7.0;

/// Whether an online run may start now: true when none ran yet, or when `DRC_DEBOUNCE` has passed since the last one.
pub fn should_run(last: Option<Instant>, now: Instant) -> bool {
    match last {
        None => true,
        Some(t) => match now.checked_duration_since(t) {
            Some(d) => d >= DRC_DEBOUNCE,
            None => true,
        },
    }
}

/// Records that the board changed. The next online run happens once the debounce allows it.
pub fn note_edit(st: &mut PcbState) {
    st.drc_pending = true;
}

/// Starts the online rule check in the background when the board changed since the last run, the
/// debounce allows it, and no mouse-held edit (`pointer_held`: a drag or move) is going on. Returns true
/// when it started a run. A change is any move of `PcbState::edit_gen` (every edit, undo, redo and MCP
/// edit bumps it), so no caller has to report it. During a drag the check waits; after the release it runs
/// once. The results arrive through `take_finished` and `settle`. The caller asks for a repaint while
/// `drc_pending` is still set, so a pending run happens even when the user stops editing.
pub fn online_tick(pcb: &Pcb, st: &mut PcbState, now: Instant, pointer_held: bool) -> bool {
    if !st.online_drc {
        st.drc_pending = false;
        return false;
    }
    if st.edit_gen != st.drc_gen {
        st.drc_pending = true;
    }
    if pointer_held || !st.drc_pending || st.drc_skip_gen == Some(st.edit_gen) || !should_run(st.drc_last_run, now) {
        return false;
    }
    if let Some(job) = &st.drc_job {
        // A full check, or an online run for the current board, is left to finish.
        if job.full || job.gen == st.edit_gen {
            return false;
        }
        cancel_superseded_online(st);
    }
    start_job(pcb, st, false, false, now);
    st.drc_pending = false;
    true
}

/// The progress window of a check that has run for `PROGRESS_AFTER`: "Checking design rules..." with a
/// Cancel button. Cancel stops the run (its results are discarded, Messages get a line when it is
/// settled) and holds the online check until the next edit. Returns true when Cancel was pressed.
pub fn progress_window(ctx: &egui::Context, st: &mut PcbState) -> bool {
    let Some(job) = st.drc_job.as_ref() else { return false };
    if job.user_cancelled || job.started.elapsed() < PROGRESS_AFTER {
        return false;
    }
    let mut cancel = false;
    crate::app::DlgWin::new("Checking design rules…", crate::app::DlgWin::shot_mode(ctx))
        .size([400.0, 130.0])
        .show(ctx, |ui| {
            ui.label("The check runs in the background. You can keep working.");
            ui.add_space(6.0);
            if crate::ui_kit::dialog_labels(ui, &["Cancel"]).is_some() {
                cancel = true;
            }
        });
    // The window's close X stops the check as Cancel does.
    if crate::app::DlgWin::take_cancel(ctx) {
        cancel = true;
    }
    if cancel {
        if let Some(job) = st.drc_job.as_mut() {
            job.user_cancelled = true;
            job.cancel.store(true, Ordering::Relaxed);
        }
        st.drc_skip_gen = Some(st.edit_gen);
    }
    cancel
}

fn severity_color(s: Severity) -> Color32 {
    match s {
        Severity::Error => Color32::from_rgb(0xff, 0x30, 0x30),
        Severity::Warning => Color32::from_rgb(0xff, 0xd8, 0x00),
        Severity::Info => Color32::from_rgb(0x5a, 0xa2, 0xe8),
    }
}

pub fn severity_name(s: Severity) -> &'static str {
    match s {
        Severity::Error => "Error",
        Severity::Warning => "Warning",
        Severity::Info => "Info",
    }
}

/// Whether a violation gets a marker on the canvas (unrouted nets do not: the rat line shows them).
fn has_marker(v: &drc::Violation) -> bool {
    v.rule != "UnRoutedNet"
}

/// Draws the stored violations over the 2D view: a circle-with-cross marker at each one, and thin
/// outlines of the items involved (pads, track segments and vias; other kinds are only marked).
pub(super) fn draw_markers(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState) {
    if !st.show_violations {
        return;
    }
    // Markers outside the view are not drawn. The items' outlines are left out while the view
    // moves; at rest they are drawn for every violation (there are few).
    let view = super::draw2d::view_box(pv, p.clip_rect());
    for (i, v) in st.violations.iter().enumerate() {
        // An unrouted net is already shown by its rat line; no marker over it.
        if !has_marker(v) {
            continue;
        }
        let col = severity_color(v.severity);
        if !crate::lod::moving() {
            for it in &v.items {
                highlight(p, pv, pcb, it, col);
            }
        }
        let at = p2(pt_mm(v.at));
        if !view.contains(at) {
            continue;
        }
        let c = pv.s(at);
        let stroke = Stroke::new(1.0_f32, col);
        if st.violation_index == Some(i) {
            p.circle_stroke(c, MARKER_R + 4.0, Stroke::new(1.5_f32, Color32::WHITE));
        }
        p.circle_stroke(c, MARKER_R, stroke);
        let r = MARKER_R - 2.0;
        p.line_segment([c - vec2(r, 0.0), c + vec2(r, 0.0)], stroke);
        p.line_segment([c - vec2(0.0, r), c + vec2(0.0, r)], stroke);
    }
}

/// Outline of one item of a violation, in the colour of its severity.
fn highlight(p: &Painter, pv: &PView, pcb: &Pcb, it: &BoardItem, col: Color32) {
    let thin = Stroke::new(1.0_f32, col);
    match *it {
        BoardItem::Pad { fp, pad } => {
            let Some(f) = pcb.footprints.get(fp) else {
                return;
            };
            let Some(pd) = pcb.def_of(f).and_then(|d| d.pads.get(pad)) else {
                return;
            };
            // The pad's own outline, turned by the pad and by the footprint (as draw_pad draws it).
            let poly = pad_outline_mm(pd).into_iter().map(|q| pv.s(fx(f, q))).collect();
            p.add(Shape::closed_line(poly, thin));
        }
        BoardItem::TrackSeg { track, seg } => {
            let Some(t) = pcb.tracks.get(track) else {
                return;
            };
            if let (Some(a), Some(b)) = (t.points.get(seg), t.points.get(seg + 1)) {
                p.line_segment([pv.s(p2(pt_mm(*a))), pv.s(p2(pt_mm(*b)))], Stroke::new(3.0_f32, col.gamma_multiply(0.5)));
            }
        }
        BoardItem::Via(i) => {
            if let Some(v) = pcb.vias.get(i) {
                let c = pv.s(p2(pt_mm(v.pos)));
                p.circle_stroke(c, v.dia.mm() / 2.0 * pv.z() + 2.0, thin);
                p.circle_filled(c, v.hole.mm() / 2.0 * pv.z(), VIA_HOLE);
            }
        }
        _ => {}
    }
}

/// Moves to the next violation (wrapping around) and centres the view on it. Returns its position.
pub fn next_violation(pcb: &Pcb, st: &mut PcbState) -> Option<Pt> {
    let n = st.violations.len();
    if n == 0 {
        st.violation_index = None;
        return None;
    }
    let i = match st.violation_index {
        Some(i) if i < n => (i + 1) % n,
        _ => 0,
    };
    goto(pcb, st, i)
}

/// Moves to the previous violation (wrapping around) and centres the view on it. Returns its position.
pub fn prev_violation(pcb: &Pcb, st: &mut PcbState) -> Option<Pt> {
    let n = st.violations.len();
    if n == 0 {
        st.violation_index = None;
        return None;
    }
    let i = match st.violation_index {
        Some(i) if i < n => (i + n - 1) % n,
        _ => n - 1,
    };
    goto(pcb, st, i)
}

fn goto(pcb: &Pcb, st: &mut PcbState, i: usize) -> Option<Pt> {
    focus_violation(pcb, st, i);
    Some(st.violations[i].at)
}

/// One row of the DRC tab of the Messages panel: a violation of the rule engine (index into
/// `PcbState::violations`, it has a marker) or a result of the legacy checks (index into `drc_legacy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DrcEntry {
    Legacy(usize),
    Violation(usize),
}

/// The rows of a board in the DRC tab: the legacy results, then the violations.
pub fn entries(st: &PcbState) -> Vec<DrcEntry> {
    (0..st.drc_legacy.len())
        .map(DrcEntry::Legacy)
        .chain((0..st.violations.len()).map(DrcEntry::Violation))
        .collect()
}

/// Removes rows of the DRC tab and their markers. A removed violation is remembered (`drc_dismissed`), so a
/// Live DRC run does not bring it back while it is unchanged. Returns how many rows went.
pub fn remove_entries(st: &mut PcbState, rows: &[DrcEntry]) -> usize {
    let mut legacy: Vec<usize> = rows.iter().filter_map(|r| if let DrcEntry::Legacy(i) = r { Some(*i) } else { None }).collect();
    let mut viol: Vec<usize> = rows
        .iter()
        .filter_map(|r| if let DrcEntry::Violation(i) = r { Some(*i) } else { None })
        .collect();
    for list in [&mut legacy, &mut viol] {
        list.sort_unstable();
        list.dedup();
    }
    let mut n = 0;
    for &i in legacy.iter().rev() {
        if i < st.drc_legacy.len() {
            st.drc_legacy.remove(i);
            n += 1;
        }
    }
    for &i in viol.iter().rev() {
        if i < st.violations.len() {
            let v = st.violations.remove(i);
            st.drc_dismissed.push(v);
            n += 1;
        }
    }
    if n > 0 {
        st.violation_index = None;
    }
    n
}

/// Removes every row of the board's DRC tab and every marker (Clear All, Reset Error Markers).
pub fn clear_entries(st: &mut PcbState) -> usize {
    let all = entries(st);
    remove_entries(st, &all)
}

/// The selection entry of an object of a violation (`None` for the board outline or an object that is gone).
pub fn item_sel(pcb: &Pcb, it: &BoardItem) -> Option<PcbSel> {
    let s = match *it {
        BoardItem::Pad { fp, pad } => PcbSel::Pad(fp, pad),
        BoardItem::TrackSeg { track, seg } => PcbSel::TrackSeg(track, seg),
        BoardItem::Via(i) => PcbSel::Via(i),
        BoardItem::Arc(i) => PcbSel::Arc(i),
        BoardItem::Fill(i) => PcbSel::Fill(i),
        BoardItem::Region(i) => PcbSel::Region(i),
        BoardItem::Pour(i) => PcbSel::Pour(i),
        BoardItem::Text(i) => PcbSel::Text(i),
        BoardItem::Line(i) => PcbSel::Line(i),
        BoardItem::KeepOut(i) => PcbSel::KeepOut(i),
        BoardItem::Outline => return None,
    };
    super::selection::exists(pcb, s).then_some(s)
}

/// Least margin (mm) around a violation's box when the view zooms onto it.
pub const FOCUS_MARGIN: f32 = 1.0;
/// Closest zoom (screen pixels per mm) the view goes to for a violation (a tiny gap is not blown up past it).
pub const FOCUS_ZOOM_MAX: f32 = 60.0;

/// The area of a violation in board mm: its marker point and the objects involved, with a margin of a
/// quarter of its size (at least `FOCUS_MARGIN`) on every side.
pub fn violation_box(pcb: &Pcb, v: &Violation) -> Rect {
    let at = p2(pt_mm(v.at));
    let bb = v
        .items
        .iter()
        .filter_map(|it| item_sel(pcb, it))
        .filter_map(|s| super::selection::object_bbox(pcb, s))
        .fold(Rect::from_min_max(at, at), |a, b| a.union(b));
    let m = (bb.width().max(bb.height()) * 0.25).max(FOCUS_MARGIN);
    bb.expand(m)
}

/// Goes to violation `i`: it becomes the highlighted marker, its objects are selected, and the view zooms onto
/// its area (now, and again before the next frame, so a board tab that was just opened fits it too).
pub fn focus_violation(pcb: &Pcb, st: &mut PcbState, i: usize) -> bool {
    let Some(v) = st.violations.get(i) else { return false };
    let sels: Vec<PcbSel> = v.items.iter().filter_map(|it| item_sel(pcb, it)).collect();
    let bb = violation_box(pcb, v);
    st.violation_index = Some(i);
    if sels.is_empty() {
        super::selection::clear(st);
    } else {
        super::selection::select_list(st, sels);
    }
    st.drc_focus = Some(bb);
    apply_focus(pcb, st);
    st.drc_focus = Some(bb);
    true
}

/// Fits the view onto a pending `drc_focus` box (board mm) in the canvas `last_rect`.
pub fn apply_focus(pcb: &Pcb, st: &mut PcbState) {
    let Some(mut bb) = st.drc_focus.take() else { return };
    if st.flip {
        bb = super::geom::flip_rect(pcb, bb);
    }
    let r = st.last_rect;
    if r.width() <= 1.0 || r.height() <= 1.0 || bb.width() <= 0.0 || bb.height() <= 0.0 {
        return;
    }
    st.zoom = (r.width() / bb.width()).min(r.height() / bb.height()).clamp(0.5, FOCUS_ZOOM_MAX);
    st.offset = (r.center() - r.min) - bb.center().to_vec2() * st.zoom;
}

/// Text of the objects of a violation, for the DRC tab ("Pad U1-1, Track #3 segment 0 (GND)").
pub fn items_text(pcb: &Pcb, v: &Violation) -> String {
    v.items.iter().map(|it| describe_item(pcb, it)).collect::<Vec<_>>().join(", ")
}

/// The location column of the DRC tab: the marker point in mm.
pub fn location_text(v: &Violation) -> String {
    format!("{:.3}, {:.3} mm", v.at[0].mm(), v.at[1].mm())
}

/// Escapes text for HTML.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// A short name for an object of a violation, e.g. "Pad U1-1" or "Track #3 segment 0 (GND)".
pub fn describe_item(pcb: &Pcb, it: &BoardItem) -> String {
    match *it {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(f) => {
                let number = pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or("?".to_string(), |p| p.number.clone());
                format!("Pad {}-{}", f.designator, number)
            }
            None => format!("Pad #{fp} pad {pad}"),
        },
        BoardItem::TrackSeg { track, seg } => {
            let net = pcb
                .tracks
                .get(track)
                .and_then(|t| pcb.net(t.net))
                .map(|n| format!(" ({})", n.name))
                .unwrap_or_default();
            format!("Track #{track} segment {seg}{net}")
        }
        BoardItem::Via(i) => format!("Via #{i}"),
        BoardItem::Arc(i) => format!("Arc #{i}"),
        BoardItem::Fill(i) => format!("Fill #{i}"),
        BoardItem::Region(i) => format!("Region #{i}"),
        BoardItem::Pour(i) => format!("Pour #{i}"),
        BoardItem::Text(i) => format!("Text #{i}"),
        BoardItem::Line(i) => format!("Line #{i}"),
        BoardItem::KeepOut(i) => format!("Keepout #{i}"),
        BoardItem::Outline => "Board outline".to_string(),
    }
}

/// Counts per rule name: (errors, warnings, infos), in rule-name order.
pub fn counts_by_rule(vs: &[Violation]) -> BTreeMap<String, (usize, usize, usize)> {
    let mut out: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for v in vs {
        let e = out.entry(v.rule.clone()).or_insert((0, 0, 0));
        match v.severity {
            Severity::Error => e.0 += 1,
            Severity::Warning => e.1 += 1,
            Severity::Info => e.2 += 1,
        }
    }
    out
}

/// The HTML report of a board's violations: a summary by rule, then one row per violation.
pub fn report_html(board: &str, pcb: &Pcb, vs: &[Violation]) -> String {
    let errors = vs.iter().filter(|v| v.severity == Severity::Error).count();
    let infos = vs.iter().filter(|v| v.severity == Severity::Info).count();
    let warnings = vs.len() - errors - infos;
    let mut h = String::new();
    let _ = write!(
        h,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{t}</title>\n<style>\n\
         body {{ font-family: sans-serif; margin: 24px; color: #222; }}\n\
         table {{ border-collapse: collapse; margin-bottom: 24px; }}\n\
         th, td {{ border: 1px solid #bbb; padding: 4px 8px; text-align: left; vertical-align: top; }}\n\
         th {{ background: #eee; }}\n.error {{ color: #b00000; }}\n.warning {{ color: #8a6d00; }}\n.info {{ color: #1f5f9e; }}\n\
         </style>\n</head>\n<body>\n",
        t = esc(&format!("Design Rule Check - {board}"))
    );
    let _ = writeln!(h, "<h1>Design Rule Check: {}</h1>", esc(board));
    let _ = writeln!(
        h,
        "<p>Total: {} violation(s), {errors} error(s), {warnings} warning(s), {infos} info.</p>",
        vs.len()
    );
    h.push_str("<h2>Summary by rule</h2>\n<table>\n<tr><th>Rule</th><th>Errors</th><th>Warnings</th><th>Info</th><th>Total</th></tr>\n");
    for (rule, (e, w, n)) in counts_by_rule(vs) {
        let _ = writeln!(h, "<tr><td>{}</td><td>{e}</td><td>{w}</td><td>{n}</td><td>{}</td></tr>", esc(&rule), e + w + n);
    }
    h.push_str("</table>\n<h2>Violations</h2>\n");
    if vs.is_empty() {
        h.push_str("<p>No violations.</p>\n");
    } else {
        h.push_str("<table>\n<tr><th>#</th><th>Severity</th><th>Rule</th><th>Message</th><th>X (mm)</th><th>Y (mm)</th><th>Layer</th><th>Items</th></tr>\n");
        for (i, v) in vs.iter().enumerate() {
            let class = match v.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Info => "info",
            };
            let items: Vec<String> = v.items.iter().map(|it| esc(&describe_item(pcb, it))).collect();
            let layer = v.layer.map(|l| l.name()).unwrap_or_default();
            let _ = writeln!(
                h,
                "<tr class=\"{class}\"><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{:.3}</td><td>{:.3}</td><td>{}</td><td>{}</td></tr>",
                i + 1,
                severity_name(v.severity),
                esc(&v.rule),
                esc(&v.message),
                v.at[0].mm(),
                v.at[1].mm(),
                esc(&layer),
                items.join("; ")
            );
        }
        h.push_str("</table>\n");
    }
    h.push_str("</body>\n</html>\n");
    h
}

#[cfg(test)]
mod tests {
    #[test]
    fn unrouted_nets_get_no_canvas_marker() {
        let mk = |rule: &str| Violation {
            rule: rule.into(),
            severity: Severity::Warning,
            message: String::new(),
            items: vec![],
            at: Default::default(),
            layer: None,
        };
        assert!(!super::has_marker(&mk("UnRoutedNet")));
        assert!(super::has_marker(&mk("Clearance")));
    }

    use super::*;
    use crate::model::Layer;
    use crate::units::Nm;
    use eframe::egui::{pos2, Rect};

    fn at(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn viol(rule: &str, sev: Severity, msg: &str, x: f64) -> Violation {
        Violation {
            rule: rule.into(),
            severity: sev,
            message: msg.into(),
            items: vec![BoardItem::Via(0)],
            at: at(x, 1.0),
            layer: Some(Layer::Top),
        }
    }

    #[test]
    fn debounce_waits_300_ms_between_runs() {
        let t0 = Instant::now();
        assert!(should_run(None, t0));
        assert!(!should_run(Some(t0), t0 + Duration::from_millis(299)));
        assert!(should_run(Some(t0), t0 + Duration::from_millis(300)));
        assert!(should_run(Some(t0), t0 + Duration::from_secs(5)));
        // A clock that went backwards must not block the run forever.
        assert!(should_run(Some(t0 + Duration::from_secs(1)), t0));
    }

    /// Waits (bounded) for the board's background check and settles it.
    fn finish_job(st: &mut PcbState) -> Outcome {
        for _ in 0..5000 {
            if let Some(done) = take_finished(st) {
                return settle(st, done);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("the background check did not finish");
    }

    #[test]
    fn online_tick_runs_once_per_debounce_window() {
        let pcb = Pcb::default();
        let mut st = PcbState::new();
        let t0 = Instant::now();
        // Nothing pending: no run.
        assert!(!online_tick(&pcb, &mut st, t0, false));
        note_edit(&mut st);
        st.edit_gen += 1;
        assert!(online_tick(&pcb, &mut st, t0, false));
        assert!(!st.drc_pending);
        assert!(matches!(finish_job(&mut st), Outcome::Stored { full: false, .. }));
        // Another edit within the window waits for the next tick after the debounce.
        st.edit_gen += 1;
        assert!(!online_tick(&pcb, &mut st, t0 + Duration::from_millis(100), false));
        assert!(st.drc_pending);
        assert!(online_tick(&pcb, &mut st, t0 + Duration::from_millis(300), false));
        finish_job(&mut st);
        // Live DRC off: nothing runs and a pending edit is dropped.
        st.online_drc = false;
        note_edit(&mut st);
        assert!(!online_tick(&pcb, &mut st, t0 + Duration::from_secs(1), false));
        assert!(!st.drc_pending);
    }

    #[test]
    fn no_online_run_during_a_drag_and_one_run_after_release() {
        let pcb = Pcb::default();
        let mut st = PcbState::new();
        let t0 = Instant::now();
        // Edits during a drag (the mouse held) start no run, however often the board changes.
        for k in 1..=5u64 {
            st.edit_gen += 1;
            assert!(!online_tick(&pcb, &mut st, t0 + Duration::from_millis(50 * k), true));
            assert!(st.drc_job.is_none(), "no check while the pointer is held");
            assert!(st.drc_pending, "the edit stays pending");
        }
        // The release: exactly one run starts.
        let release = t0 + Duration::from_secs(1);
        assert!(online_tick(&pcb, &mut st, release, false));
        assert!(!online_tick(&pcb, &mut st, release, false), "a run for this board is already going");
        assert!(matches!(finish_job(&mut st), Outcome::Stored { .. }));
        assert!(!st.drc_pending, "settled: the board is checked");
        // Nothing changed since: no further run.
        assert!(!online_tick(&pcb, &mut st, release + Duration::from_secs(1), false));
        assert_eq!(st.drc_gen, st.edit_gen);
    }

    #[test]
    fn stale_result_is_discarded_when_the_board_changed() {
        let pcb = Pcb::default();
        let mut st = PcbState::new();
        let t0 = Instant::now();
        st.violations = vec![Violation {
            rule: "Kept".into(),
            severity: Severity::Error,
            message: "from the last good check".into(),
            items: vec![],
            at: at(0.0, 0.0),
            layer: None,
        }];
        st.edit_gen = 1;
        assert!(online_tick(&pcb, &mut st, t0, false));
        // The board changes while the run is going: its results are for an older board.
        st.edit_gen = 2;
        assert!(matches!(finish_job(&mut st), Outcome::Stale));
        assert_eq!(st.violations.len(), 1, "the stale results are not stored");
        assert_eq!(st.violations[0].rule, "Kept");
        assert_ne!(st.drc_gen, st.edit_gen, "the board is still unchecked");
        assert!(st.drc_pending);
        // The next run, after the debounce, checks the current board.
        assert!(online_tick(&pcb, &mut st, t0 + Duration::from_secs(1), false));
        assert!(matches!(finish_job(&mut st), Outcome::Stored { .. }));
        assert_eq!(st.drc_gen, 2);
        assert!(st.violations.is_empty());
    }

    #[test]
    fn a_cancelled_check_posts_nothing_and_holds_the_online_run() {
        let pcb = Pcb::default();
        let mut st = PcbState::new();
        let t0 = Instant::now();
        st.edit_gen = 1;
        // The user pressed Cancel (the progress window): the run ends without violations.
        st.drc_skip_gen = Some(st.edit_gen);
        let done = Completed {
            gen: 1,
            full: false,
            user_cancelled: true,
            result: None,
        };
        assert!(matches!(settle(&mut st, done), Outcome::Cancelled));
        assert_eq!(st.drc_gen, 0, "nothing was checked");
        // Held until the board changes.
        assert!(!online_tick(&pcb, &mut st, t0, false));
        st.edit_gen = 2;
        assert!(online_tick(&pcb, &mut st, t0, false));
        finish_job(&mut st);
    }

    #[test]
    fn a_worker_that_ends_without_a_result_is_reported_as_lost() {
        let mut st = PcbState::new();
        let done = Completed {
            gen: 0,
            full: true,
            user_cancelled: false,
            result: None,
        };
        assert!(matches!(settle(&mut st, done), Outcome::Lost { full: true }));
    }

    #[test]
    fn next_and_prev_cycle_and_centre_on_the_violation() {
        let pcb = Pcb::default();
        let mut st = PcbState::new();
        assert_eq!(next_violation(&pcb, &mut st), None);
        assert_eq!(prev_violation(&pcb, &mut st), None);
        st.violations = vec![
            viol("A", Severity::Error, "a", 1.0),
            viol("B", Severity::Warning, "b", 2.0),
            viol("C", Severity::Error, "c", 3.0),
        ];
        assert_eq!(next_violation(&pcb, &mut st), Some(at(1.0, 1.0)));
        assert_eq!(next_violation(&pcb, &mut st), Some(at(2.0, 1.0)));
        assert_eq!(next_violation(&pcb, &mut st), Some(at(3.0, 1.0)));
        assert_eq!(next_violation(&pcb, &mut st), Some(at(1.0, 1.0)), "wraps to the first");
        assert_eq!(prev_violation(&pcb, &mut st), Some(at(3.0, 1.0)), "wraps to the last");
        assert_eq!(st.violation_index, Some(2));
        assert!(st.zoom >= 20.0, "zoomed in on the violation");
        // The view is centred on the violation: its screen position is the centre of the editor.
        assert_eq!(st.last_rect, Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)));
        let at = st.violations[2].at;
        let screen = st.offset + p2(pt_mm(at)).to_vec2() * st.zoom;
        assert!((screen.x - 400.0).abs() < 1e-3 && (screen.y - 300.0).abs() < 1e-3);
    }

    #[test]
    fn online_check_follows_edit_gen_not_only_flagged_edits() {
        // Undo, redo and MCP edits bump `edit_gen` without calling `note_edit`: the check still runs.
        let pcb = Pcb::default();
        let mut st = PcbState::new();
        let t0 = Instant::now();
        assert!(!online_tick(&pcb, &mut st, t0, false), "an untouched board is not checked");
        st.edit_gen += 1;
        assert!(online_tick(&pcb, &mut st, t0, false));
        finish_job(&mut st);
        assert_eq!(st.drc_gen, st.edit_gen);
        assert!(!online_tick(&pcb, &mut st, t0 + Duration::from_secs(1), false), "same generation: no new run");
        // A second bump within the debounce waits, then runs.
        st.edit_gen += 1;
        assert!(!online_tick(&pcb, &mut st, t0 + Duration::from_millis(100), false));
        assert!(st.drc_pending);
        assert!(online_tick(&pcb, &mut st, t0 + Duration::from_millis(300), false));
        finish_job(&mut st);
        assert_eq!(st.drc_gen, st.edit_gen);
    }

    #[test]
    fn cancelled_check_stops_run_cancellable_early() {
        use std::sync::atomic::AtomicBool;
        let pcb = Pcb::default();
        let set = Arc::new(AtomicBool::new(true));
        assert!(crate::drc::run_cancellable(&pcb, &DrcOptions::default(), &set).is_none());
        let clear = Arc::new(AtomicBool::new(false));
        assert_eq!(crate::drc::run_cancellable(&pcb, &DrcOptions::default(), &clear), Some(vec![]));
        // The flag is not left set on the thread for the next run.
        assert!(!crate::drc::cancelled());
    }

    #[test]
    fn report_has_summary_and_every_violation_escaped() {
        let pcb = Pcb::default();
        let vs = vec![
            viol("Clearance", Severity::Error, "Gap 0.1mm < 0.2mm between <A> & \"B\"", 1.0),
            viol("Clearance", Severity::Warning, "second", 2.0),
            viol("Width", Severity::Error, "too thin", 3.0),
        ];
        let html = report_html("Demo<Board>", &pcb, &vs);
        assert!(html.contains("<h1>Design Rule Check: Demo&lt;Board&gt;</h1>"));
        assert!(html.contains("3 violation(s), 2 error(s), 1 warning(s), 0 info"));
        // Summary by rule: Clearance has 1 error and 1 warning, Width 1 error.
        assert!(html.contains("<tr><td>Clearance</td><td>1</td><td>1</td><td>0</td><td>2</td></tr>"));
        assert!(html.contains("<tr><td>Width</td><td>1</td><td>0</td><td>0</td><td>1</td></tr>"));
        assert!(html.contains("Gap 0.1mm &lt; 0.2mm between &lt;A&gt; &amp; &quot;B&quot;"), "message escaped");
        assert!(!html.contains("<A>"));
        assert!(html.contains("second"));
        assert!(html.contains("too thin"));
        assert_eq!(html.matches("<tr class=").count(), 3, "one row per violation");
        assert!(html.contains("Via #0"));
    }

    #[test]
    fn report_without_violations_says_so() {
        let html = report_html("B", &Pcb::default(), &[]);
        assert!(html.contains("No violations."));
        assert!(html.contains("0 violation(s)"));
    }

    #[test]
    fn counts_group_by_rule() {
        let vs = vec![
            viol("X", Severity::Error, "", 0.0),
            viol("X", Severity::Error, "", 0.0),
            viol("Y", Severity::Warning, "", 0.0),
            viol("Y", Severity::Info, "", 0.0),
        ];
        let c = counts_by_rule(&vs);
        assert_eq!(c.get("X"), Some(&(2, 0, 0)));
        assert_eq!(c.get("Y"), Some(&(0, 1, 1)));
    }

    #[test]
    fn esc_handles_all_special_characters() {
        assert_eq!(esc("<a href='x'>&\"</a>"), "&lt;a href=&#39;x&#39;&gt;&amp;&quot;&lt;/a&gt;");
    }
}
