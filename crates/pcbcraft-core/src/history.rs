//! The undo history every document with its own edits uses: snapshots of its state, one per settled step.
//!
//! A step is the state before an edit. `observe` is called once per frame with the current state: a change
//! that has settled (no pointer held, no text field with the keyboard) becomes one step, so a drag, a typed
//! name or a run of field edits made in one settled spell is one undo step. `record` pushes a step at once
//! for changes made by one action (a rename, a move). Undo and redo swap the snapshots; the caller applies them.

/// Steps kept for undo.
pub const STEPS: usize = 100;

#[derive(Clone, Debug)]
pub struct Steps<T> {
    /// The state as it was at the last settled step (what the next undo returns to).
    base: Option<T>,
    undo: Vec<T>,
    redo: Vec<T>,
}

impl<T> Default for Steps<T> {
    fn default() -> Self {
        Steps {
            base: None,
            undo: vec![],
            redo: vec![],
        }
    }
}

impl<T: Clone> Steps<T> {
    /// Whether an undo would change something.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether a redo would change something.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Looks at the state after a frame. `same` says whether it is the state of the base. When it is not and the
    /// edit has settled (`idle`), the base becomes one step and `now()` the new base. While the edit goes on, the
    /// base stays. The first call only sets the base.
    pub fn observe(&mut self, same: bool, idle: bool, now: impl FnOnce() -> T) {
        if self.base.is_none() {
            self.base = Some(now());
        } else if !same && idle {
            self.push_step(now());
        }
    }

    /// Pushes the state before one whole action as a step (the state the action starts from) and forgets the redo steps.
    pub fn record(&mut self, before: T) {
        self.push_step_with(before);
    }

    /// Sets the base to `now` without making a step: the state changed in a way the history does not own
    /// (another document, a selection).
    pub fn rebase(&mut self, now: T) {
        self.base = Some(now);
    }

    /// Forgets the base, so the next `observe` takes the state it sees as the base.
    pub fn forget(&mut self) {
        self.base = None;
    }

    /// The base: the state at the last settled step.
    pub fn base(&self) -> Option<&T> {
        self.base.as_ref()
    }

    /// Settles the current change, if any, before an undo or redo: the step is made (`same` as in `observe`).
    pub fn settle(&mut self, same: bool, now: impl FnOnce() -> T) {
        self.observe(same, true, now);
    }

    /// Takes back the last step: `cur` (the present state) goes to the redo steps and the step is returned.
    pub fn undo(&mut self, cur: T) -> Option<T> {
        let prev = self.undo.pop()?;
        self.redo.push(cur);
        self.base = Some(prev.clone());
        Some(prev)
    }

    /// Re-applies the last undone step: `cur` goes back to the undo steps and the step is returned.
    pub fn redo(&mut self, cur: T) -> Option<T> {
        let next = self.redo.pop()?;
        self.undo.push(cur);
        self.base = Some(next.clone());
        Some(next)
    }

    /// Undo into `cur` (the state is replaced by the step taken back). False when there is no step.
    #[cfg(any(test, feature = "test-support"))]
    pub fn step_undo(&mut self, cur: &mut T) -> bool {
        match self.undo(cur.clone()) {
            Some(prev) => {
                *cur = prev;
                true
            }
            None => false,
        }
    }

    /// Redo into `cur` (see `step_undo`).
    #[cfg(any(test, feature = "test-support"))]
    pub fn step_redo(&mut self, cur: &mut T) -> bool {
        match self.redo(cur.clone()) {
            Some(next) => {
                *cur = next;
                true
            }
            None => false,
        }
    }

    fn push_step(&mut self, now: T) {
        if let Some(prev) = self.base.replace(now) {
            self.push_step_with(prev);
        }
    }

    fn push_step_with(&mut self, before: T) {
        self.undo.push(before);
        self.redo.clear();
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settled_change_is_one_step_and_undo_redo_swap_it() {
        let mut h: Steps<i32> = Steps::default();
        h.observe(true, true, || 1);
        // Typing spans several frames while the edit is not settled: one step when it settles.
        h.observe(false, false, || 2);
        h.observe(false, false, || 3);
        h.observe(false, true, || 3);
        assert!(h.can_undo());
        assert_eq!(h.undo(3), Some(1));
        assert!(!h.can_undo() && h.can_redo());
        assert_eq!(h.redo(1), Some(3));
        assert!(!h.can_redo());
    }

    #[test]
    fn a_new_step_forgets_the_redo_steps() {
        let mut h: Steps<i32> = Steps::default();
        h.observe(true, true, || 1);
        h.observe(false, true, || 2);
        assert_eq!(h.undo(2), Some(1));
        h.observe(false, true, || 5);
        assert!(!h.can_redo());
        assert_eq!(h.undo(5), Some(1));
    }

    #[test]
    fn record_and_rebase_do_what_they_say() {
        let mut h: Steps<&str> = Steps::default();
        h.record("start");
        assert_eq!(h.undo("end"), Some("start"));
        assert!(h.can_redo());
        // A rebase is no step: after it the base is the state given, and an unchanged frame makes nothing.
        h.rebase("elsewhere");
        assert_eq!(h.base(), Some(&"elsewhere"));
        h.observe(true, true, || "elsewhere");
        assert!(!h.can_undo());
    }

    #[test]
    fn forget_takes_the_next_state_as_the_base() {
        let mut h: Steps<i32> = Steps::default();
        h.observe(true, true, || 1);
        h.forget();
        h.observe(false, true, || 9);
        assert!(!h.can_undo(), "the first state after a forget is no step");
    }

    #[test]
    fn steps_are_capped() {
        let mut h: Steps<usize> = Steps::default();
        h.observe(true, true, || 0);
        for i in 1..=(STEPS + 10) {
            h.observe(false, true, || i);
        }
        let mut n = 0;
        while h.undo(0).is_some() {
            n += 1;
        }
        assert_eq!(n, STEPS);
    }
}
