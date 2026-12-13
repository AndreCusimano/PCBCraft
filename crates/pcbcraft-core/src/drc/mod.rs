//! Design rule check on the rule set. The engine collects the violations of every
//! check module: `clearance`, `sizes`, `misc`. Live DRC, markers and reports are in `pcb/drc_view.rs`.

pub mod clearance;
pub mod clearance3d;
pub mod ctx;
pub mod hdi;
pub mod mask;
pub mod matrix;
pub mod misc;
pub mod nettie;
pub mod planes;
pub mod pours;
pub mod return_path;
pub mod sizes;

use crate::model::{BoardItem, Layer, Pcb};
use crate::units::Pt;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    /// A note on the state of the board, not a fault: the open connections of a board still being routed
    /// (UnRoutedNet). Sorted after the warnings.
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Violation {
    /// Name of the rule that was broken (e.g. "Clearance").
    pub rule: String,
    pub severity: Severity,
    /// One line, e.g. "Clearance 0.150mm < 0.200mm between Track on Top Layer (GND) and Pad U1-1 (VCC)".
    pub message: String,
    /// The objects involved (one or two).
    pub items: Vec<BoardItem>,
    /// Where to put the marker.
    pub at: Pt,
    pub layer: Option<Layer>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct DrcOptions {
    /// Rule kind names to run (`RuleKind::kind_name`); empty = all.
    pub only: Vec<String>,
    /// Stop after this many violations (0 = no limit).
    pub max: usize,
}

/// Runs every check of the board's rule set and returns the violations, sorted: errors first, then
/// by rule name, then by position (x, y), then by message. Duplicates are removed.
///
/// `opts.only` keeps only the violations whose `rule` is in the list (the checks are all run and
/// filtered; a check that is not wanted costs time, not correctness). `opts.max` > 0 truncates the
/// sorted list.
pub fn run(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    run_cancellable(pcb, opts, &Arc::new(AtomicBool::new(false))).unwrap_or_default()
}

thread_local! {
    /// The cancel flag of the check running on this thread (set by `run_cancellable`).
    static CANCEL: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// True when the check running on this thread was cancelled. The check loops call it between items, so
/// a cancelled run stops early; `run_cancellable` then returns None.
pub fn cancelled() -> bool {
    CANCEL.with(|c| c.borrow().as_ref().is_some_and(|f| f.load(Ordering::Relaxed)))
}

/// `run` that stops when `cancel` is set: checked between the check modules and inside the heavy loops
/// (`cancelled`). Returns None when it was cancelled (no partial result is returned). Runs on the calling
/// thread, so the caller moves it to a worker thread to keep the UI free.
pub fn run_cancellable(pcb: &Pcb, opts: &DrcOptions, cancel: &Arc<AtomicBool>) -> Option<Vec<Violation>> {
    let prev = CANCEL.with(|c| c.replace(Some(cancel.clone())));
    let out = collect(pcb, opts);
    CANCEL.with(|c| *c.borrow_mut() = prev);
    out.map(|v| finish(v, opts))
}

/// The violations of every check module, before `finish`; None when cancelled.
fn collect(pcb: &Pcb, opts: &DrcOptions) -> Option<Vec<Violation>> {
    type Check = fn(&Pcb, &DrcOptions) -> Vec<Violation>;
    let checks: [Check; 10] = [
        clearance::check,
        sizes::check,
        misc::check,
        pours::check,
        planes::check,
        mask::check,
        nettie::check,
        hdi::check,
        clearance3d::check,
        return_path::check,
    ];
    let mut out = vec![];
    for check in checks {
        if cancelled() {
            return None;
        }
        out.extend(check(pcb, opts));
    }
    if cancelled() {
        return None;
    }
    Some(out)
}

/// Filters by `opts.only`, sorts, removes duplicates and applies `opts.max`.
fn finish(mut v: Vec<Violation>, opts: &DrcOptions) -> Vec<Violation> {
    if !opts.only.is_empty() {
        v.retain(|x| opts.only.contains(&x.rule));
    }
    v.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.rule.cmp(&b.rule))
            .then_with(|| (a.at[0].0, a.at[1].0).cmp(&(b.at[0].0, b.at[1].0)))
            .then_with(|| a.message.cmp(&b.message))
    });
    v.dedup();
    if opts.max > 0 {
        v.truncate(opts.max);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::rules::{Rule, RuleKind, Scope};
    use crate::model::Track;
    use crate::units::Nm;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// Three tracks: GND and VCC 0.1 mm apart on Top (one clearance violation), and a third pair
    /// of VCC/OUT 0.1 mm apart on Bottom (a second violation).
    fn board() -> Pcb {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        let out = p.add_net("OUT", "Default");
        let seg = |y: f64| vec![[mm(0.0), mm(y)], [mm(10.0), mm(y)]];
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.25),
            points: seg(0.0),
            net: gnd,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.25),
            points: seg(0.35),
            net: vcc,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Bottom,
            width: mm(0.25),
            points: seg(5.0),
            net: vcc,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Bottom,
            width: mm(0.25),
            points: seg(5.35),
            net: out,
        });
        p
    }

    #[test]
    fn run_collects_and_sorts_clearance_violations() {
        let p = board();
        let v = run(
            &p,
            &DrcOptions {
                only: vec!["Clearance".into()],
                max: 0,
            },
        );
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|x| x.rule == "Clearance" && x.severity == Severity::Error));
        // Sorted by position: the Top pair (y = 0.225) before the Bottom pair (y = 5.225).
        assert_eq!(v[0].layer, Some(Layer::Top));
        assert_eq!(v[1].layer, Some(Layer::Bottom));
    }

    #[test]
    fn only_filters_by_rule_name() {
        let p = board();
        let clear = run(
            &p,
            &DrcOptions {
                only: vec!["Clearance".into()],
                max: 0,
            },
        );
        assert_eq!(clear.len(), 2);
        let width = run(
            &p,
            &DrcOptions {
                only: vec!["Width".into()],
                max: 0,
            },
        );
        assert!(width.is_empty());
    }

    #[test]
    fn max_limits_the_result() {
        let p = board();
        let only = vec!["Clearance".to_string()];
        let v = run(&p, &DrcOptions { only: only.clone(), max: 1 });
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].layer, Some(Layer::Top));
        assert_eq!(run(&p, &DrcOptions { only, max: 0 }).len(), 2);
    }

    #[test]
    fn net_rule_changes_the_result_of_run() {
        let mut p = board();
        // A 0.05 mm rule on VCC (priority 1 beats the 0.2 mm default for every VCC pair): both
        // pairs of 0.1 mm gaps pass.
        p.rules
            .add(Rule {
                name: "VCC".into(),
                enabled: true,
                priority: 1,
                scope: Scope::Net("VCC".into()),
                scope2: Scope::All,
                kind: RuleKind::Clearance { min: mm(0.05) },
            })
            .unwrap();
        assert!(run(
            &p,
            &DrcOptions {
                only: vec!["Clearance".into()],
                max: 0
            }
        )
        .is_empty());
    }

    #[test]
    fn finish_removes_duplicates_and_puts_errors_first() {
        let mk = |rule: &str, sev: Severity, x: i64| Violation {
            rule: rule.into(),
            severity: sev,
            message: format!("{rule} {x}"),
            items: vec![],
            at: [Nm(x), Nm(0)],
            layer: None,
        };
        let v = vec![
            mk("Width", Severity::Warning, 5),
            mk("Clearance", Severity::Error, 9),
            mk("Clearance", Severity::Error, 9),
            mk("Clearance", Severity::Error, 1),
        ];
        let out = finish(v, &DrcOptions::default());
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].at[0], Nm(1));
        assert_eq!(out[1].at[0], Nm(9));
        assert_eq!(out[2].severity, Severity::Warning);
    }
}
