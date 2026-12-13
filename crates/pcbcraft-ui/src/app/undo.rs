//! Undo and redo as Edit > Undo / Redo and Cmd/Ctrl+Z use them. Every document keeps its own history (the
//! schematic and board, a library document, a template, a drawing, the rules, the stack-up, the variants, an
//! output job, an assembly). The project tree (renames and moves of projects and documents) has an app-level
//! history; it is used when the focused document has no step to undo.

use super::*;
use crate::model::Workspace;

/// The names and order of the projects and their documents: what a rename or a move changes.
pub(super) type TreeSnap = Vec<(String, Vec<(u64, String)>)>;

/// The project tree as it is now.
pub(crate) fn tree_snap(ws: &Workspace) -> TreeSnap {
    ws.projects
        .iter()
        .map(|p| (p.name.clone(), p.docs.iter().map(|d| (d.id, d.name.clone())).collect()))
        .collect()
}

/// Puts the names and order of `snap` back. Documents are found by id, so their contents are not touched; a
/// document the snapshot does not name (made later) stays after the ones it names.
pub(crate) fn apply_tree(ws: &mut Workspace, snap: &TreeSnap) {
    for (p, (name, docs)) in ws.projects.iter_mut().zip(snap) {
        p.name = name.clone();
        let mut rest = std::mem::take(&mut p.docs);
        let mut order = Vec::with_capacity(rest.len());
        for (id, dname) in docs {
            if let Some(at) = rest.iter().position(|d| d.id == *id) {
                let mut d = rest.remove(at);
                d.name = dname.clone();
                order.push(d);
            }
        }
        order.extend(rest);
        p.docs = order;
    }
}

impl WorkbenchApp {
    /// Edit > Undo (`redo` false) or Edit > Redo, and their keys: the focused document's own history when it has a step,
    /// else the project tree's.
    pub(super) fn history_step(&mut self, ctx: &egui::Context, redo: bool) {
        let (can_undo, can_redo) = self.doc_history_flags();
        if if redo { can_redo } else { can_undo } {
            self.doc_history_step(ctx, redo);
        } else {
            self.tree_history_step(redo);
        }
        ctx.request_repaint();
    }

    /// (can undo, can redo) of the focused document's own history.
    pub(super) fn doc_history_flags(&self) -> (bool, bool) {
        let Some(id) = self.active else { return (false, false) };
        self.history_flags(id, self.states.get(&id))
    }

    /// (can undo, can redo) of the project tree's history.
    pub(super) fn tree_history_flags(&self) -> (bool, bool) {
        (self.tree_steps.can_undo(), self.tree_steps.can_redo())
    }

    /// Records the project tree as it was before one rename or move (no step when nothing changed).
    pub(super) fn tree_record(&mut self, before: TreeSnap) {
        if before != tree_snap(&self.ws) {
            self.tree_steps.record(before);
        }
    }

    /// Steps the project tree's history. False when there is no step.
    pub(super) fn tree_history_step(&mut self, redo: bool) -> bool {
        let cur = tree_snap(&self.ws);
        let step = if redo { self.tree_steps.redo(cur) } else { self.tree_steps.undo(cur) };
        match step {
            Some(s) => {
                apply_tree(&mut self.ws, &s);
                self.status = if redo { "Redo".into() } else { "Undo".into() };
                true
            }
            None => false,
        }
    }

    /// The focused document's history step: each kind's own history.
    fn doc_history_step(&mut self, ctx: &egui::Context, redo: bool) {
        let is_pcb = self.kind_tag() == 2;
        if self.projlib_step(!redo) || self.rules_undo_step(!redo) {
        } else if let Some(id) = self.active.filter(|id| self.is_outjob_doc(*id)) {
            self.outjob_undo(id, redo);
        } else if let Some(id) = self.active.filter(|_| matches!(self.active_kind(), Some(DocKind::Stackup(_)))) {
            self.stackup_history(ctx, id, !redo);
        } else if let Some(id) = self.active_variants() {
            self.variants_step(id, redo)
        } else if let Some(id) = self.active_template() {
            self.template_history_step(ctx, id, !redo);
        } else if let Some(id) = self
            .active
            .filter(|id| matches!(find_doc(&self.ws, *id).map(|d| &d.kind), Some(DocKind::LibDoc(_))))
        {
            self.lib_history_step(id, redo);
        } else if let Some(id) = self
            .active
            .filter(|id| matches!(find_doc(&self.ws, *id).map(|d| &d.kind), Some(DocKind::Drawing(_))))
        {
            self.drawing_history_step(id, redo);
        } else if is_pcb {
            self.pcb_history(if redo { pcb::redo } else { pcb::undo });
            self.rules_after_board_history()
        } else if matches!(self.active_kind(), Some(DocKind::Assembly(_))) {
            self.asm_undo(redo);
        } else {
            self.with_sheet(if redo { sheet::redo } else { sheet::undo })
        }
    }

    /// Edit > Undo and Redo of drawing `id`: its own snapshots (`DrawingHistory`), applied to the stored drawing.
    fn drawing_history_step(&mut self, id: u64, redo: bool) -> bool {
        let mut hist = std::mem::take(&mut self.state(id).drawing);
        let done = match find_doc_mut(&mut self.ws, id).map(|d| &mut d.kind) {
            Some(DocKind::Drawing(d)) => {
                let cur = (**d).clone();
                let step = if redo { hist.redo.pop() } else { hist.undo.pop() };
                match step {
                    Some(next) => {
                        if redo {
                            hist.undo.push(cur)
                        } else {
                            hist.redo.push(cur)
                        }
                        **d = next;
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        };
        self.state(id).drawing = hist;
        if done {
            self.state(id).modified = true;
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Steps;
    use crate::model::{DocKind, Document, Project, Workspace};

    fn doc(id: u64, name: &str) -> Document {
        Document {
            id,
            name: name.into(),
            kind: DocKind::Bom,
        }
    }

    fn ws() -> Workspace {
        let mut a = Project::new("Alpha".into());
        a.docs.push(doc(1, "Main.SchDoc"));
        a.docs.push(doc(2, "Power.SchDoc"));
        let mut b = Project::new("Beta".into());
        b.docs.push(doc(3, "Board.PcbDoc"));
        Workspace {
            name: "W".into(),
            projects: vec![a, b],
            next_id: 10,
            format: 2,
        }
    }

    /// Renames and moves are steps of the project tree; undo and redo put the names and the order back.
    #[test]
    fn a_rename_and_a_move_are_undone_and_redone() {
        let mut w = ws();
        let mut h: Steps<TreeSnap> = Steps::default();
        let start = tree_snap(&w);
        // Rename the project Beta (one step), then move Power above Main (another).
        h.record(start.clone());
        w.projects[1].name = "Gamma".into();
        let renamed = tree_snap(&w);
        h.record(renamed.clone());
        let p = &mut w.projects[0];
        let d = p.docs.remove(1);
        p.docs.insert(0, d);
        let moved = tree_snap(&w);
        assert_eq!(moved[0].1[0].1, "Power.SchDoc");

        let prev = h.undo(tree_snap(&w)).unwrap();
        apply_tree(&mut w, &prev);
        assert_eq!(tree_snap(&w), renamed, "the move is undone");
        let prev = h.undo(tree_snap(&w)).unwrap();
        apply_tree(&mut w, &prev);
        assert_eq!(tree_snap(&w), start, "the rename is undone");
        assert_eq!(w.projects[1].name, "Beta");
        assert!(!h.can_undo());

        let next = h.redo(tree_snap(&w)).unwrap();
        apply_tree(&mut w, &next);
        assert_eq!(tree_snap(&w), renamed);
        let next = h.redo(tree_snap(&w)).unwrap();
        apply_tree(&mut w, &next);
        assert_eq!(tree_snap(&w), moved);
        assert_eq!(w.projects[0].docs[0].id, 2, "the document itself is the same one");
    }

    /// Only the names and order of the tree are the snapshot: documents made after the snapshot stay.
    #[test]
    fn a_document_made_after_the_snapshot_is_kept() {
        let mut w = ws();
        let before = tree_snap(&w);
        w.projects[0].docs.push(doc(9, "Later.SchDoc"));
        apply_tree(&mut w, &before);
        assert!(w.projects[0].docs.iter().any(|d| d.id == 9));
        assert_eq!(w.projects[0].docs.len(), 3);
    }
}
