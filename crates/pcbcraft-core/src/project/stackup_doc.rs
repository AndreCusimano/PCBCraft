//! Stack-up documents: a project document (`DocKind::Stackup`) that boards link to through
//! `Pcb::stackup_doc`. Creating one from a board or from a preset, linking and unlinking boards, and keeping
//! the copies in step in both directions.
//!
//! Who wins: a stack changed on a linked board (Layer Stack dialog, stack-up / HDI / impedance tools,
//! undo and redo) is copied into the document; the document is then copied into every other linked board.
//! A change made to the document itself (its view) is copied into the linked boards. A board keeps its own
//! copy (`Pcb::stackup`) so everything that reads a board alone keeps working, and unlinking keeps that copy.
//!
//! `poll` does the work on a `Project`; the app (`app/mcp_stackupdoc.rs`) calls it every frame and after
//! undo/redo, and turns the boards it changed into undo steps. Pure functions here, no UI.

use std::collections::HashMap;

use super::sync;
use crate::board::stackup_ops::{self, PresetKind};
use crate::model::{DocKind, Document, Pcb, Project, Stackup, Workspace};

/// A linked board whose stack-up `poll` replaced. `before` is the board's state before the change; it is
/// given only when the caller asked for undo steps (`record = true`) and the document was already known.
pub struct SyncedBoard {
    pub board: u64,
    pub before: Option<Pcb>,
}

/// What `poll` saw at its last run: the stack-up documents and the edit counters of the linked boards.
/// `remember` refreshes it; a board or document that was never seen is brought in step silently.
#[derive(Default)]
pub struct StackWatch {
    docs: HashMap<u64, Stackup>,
    gens: HashMap<u64, u64>,
}

impl StackWatch {
    /// Records the current stack-up documents and the edit counters of the linked boards as seen.
    /// Call it after every poll and after the app has bumped the counters of the boards it changed.
    pub fn remember(&mut self, project: &Project, gen_of: &dyn Fn(u64) -> u64) {
        for d in &project.docs {
            match &d.kind {
                DocKind::Stackup(s) => {
                    if self.docs.get(&d.id) != Some(&**s) {
                        self.docs.insert(d.id, (**s).clone());
                    }
                }
                DocKind::Pcb(p) if p.stackup_doc.is_some() => {
                    self.gens.insert(d.id, gen_of(d.id));
                }
                _ => {}
            }
        }
    }
}

/// Brings the linked boards of `project` in step with their stack-up documents.
///
/// 1. A linked board whose edit counter moved since the last `remember` has edited its stack: its copy
///    goes into the document (only if it differs).
/// 2. Every linked board whose copy differs from its document takes the document's stack.
///
/// Returns the boards whose stack changed. With `record`, each of them carries its state before the change
/// (for an undo step), except boards whose document was never seen (those are brought in step silently).
/// The caller bumps the edit counter of each returned board and calls `remember`.
pub fn poll(project: &mut Project, watch: &StackWatch, gen_of: &dyn Fn(u64) -> u64, record: bool) -> Vec<SyncedBoard> {
    let links: Vec<(u64, u64)> = project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Pcb(p) => p.stackup_doc.map(|s| (d.id, s)),
            _ => None,
        })
        .collect();
    for &(board, doc) in &links {
        if watch.gens.get(&board).is_some_and(|&seen| seen != gen_of(board)) {
            let copy = board_pcb(project, board).map(|p| p.stackup.clone());
            if let (Some(copy), Some(stack)) = (copy, doc_stack_mut(project, doc)) {
                if *stack != copy {
                    *stack = copy;
                }
            }
        }
    }
    let mut out = vec![];
    for &(board, doc) in &links {
        let Some(stack) = sync::stackup_doc(project, doc).cloned() else { continue };
        let Some(pcb) = board_pcb_mut(project, board) else { continue };
        if pcb.stackup == stack {
            continue;
        }
        let before = (record && watch.docs.contains_key(&doc)).then(|| pcb.clone());
        pcb.stackup = stack;
        out.push(SyncedBoard { board, before });
    }
    out
}

/// Creates a stack-up document from the stack of PCB `board_doc` and links that board to it.
/// Fails when the board is already linked (unlink it first) or is not a PCB of project `project`.
pub fn create_from_board(ws: &mut Workspace, project: usize, board_doc: u64) -> Result<u64, String> {
    let proj = ws.projects.get(project).ok_or("No such project")?;
    let pcb = board_pcb(proj, board_doc).ok_or("Not a PCB in this project")?;
    if let Some(sd) = pcb.stackup_doc {
        let name = proj.docs.iter().find(|d| d.id == sd).map(|d| d.name.clone()).unwrap_or_default();
        return Err(format!("The board is already linked to stack-up '{name}'; unlink it first"));
    }
    let stack = pcb.stackup.clone();
    let name = doc_name(proj, "Stackup");
    let id = add_doc(ws, project, name, DocKind::Stackup(Box::new(stack.clone())));
    let pcb = board_pcb_mut(&mut ws.projects[project], board_doc).ok_or("Not a PCB in this project")?;
    pcb.stackup_doc = Some(id);
    pcb.stackup = stack;
    Ok(id)
}

/// Creates a stack-up document from a preset (`stackup_ops::preset_with`, no planes). It is linked to no
/// board; use `link` for that.
pub fn create_from_preset(ws: &mut Workspace, project: usize, layers: usize, thickness_mm: f64, hdi: PresetKind) -> Result<u64, String> {
    let proj = ws.projects.get(project).ok_or("No such project")?;
    let stack = stackup_ops::preset_with(layers, thickness_mm, hdi, false)?;
    let name = doc_name(proj, "Stackup");
    Ok(add_doc(ws, project, name, DocKind::Stackup(Box::new(stack))))
}

/// Links PCB `board_doc` to the stack-up document `stackup_doc` of the same project (its stack is copied
/// into the board), or unlinks it with `None`. Unlinking keeps the board's copy as its own stack.
pub fn link(ws: &mut Workspace, project: usize, board_doc: u64, stackup_doc: Option<u64>) -> Result<(), String> {
    let proj = ws.projects.get_mut(project).ok_or("No such project")?;
    let stack = match stackup_doc {
        Some(s) => Some(
            sync::stackup_doc(proj, s)
                .cloned()
                .ok_or_else(|| format!("Document {s} is not a stack-up in this project"))?,
        ),
        None => None,
    };
    let pcb = board_pcb_mut(proj, board_doc).ok_or("Not a PCB in this project")?;
    pcb.stackup_doc = stackup_doc;
    if let Some(stack) = stack {
        pcb.stackup = stack;
    }
    Ok(())
}

fn board_pcb(project: &Project, board: u64) -> Option<&Pcb> {
    project.docs.iter().find(|d| d.id == board).and_then(|d| match &d.kind {
        DocKind::Pcb(p) => Some(&**p),
        _ => None,
    })
}

fn board_pcb_mut(project: &mut Project, board: u64) -> Option<&mut Pcb> {
    project.docs.iter_mut().find(|d| d.id == board).and_then(|d| match &mut d.kind {
        DocKind::Pcb(p) => Some(&mut **p),
        _ => None,
    })
}

fn doc_stack_mut(project: &mut Project, id: u64) -> Option<&mut Stackup> {
    project.docs.iter_mut().find(|d| d.id == id).and_then(|d| match &mut d.kind {
        DocKind::Stackup(s) => Some(&mut **s),
        _ => None,
    })
}

fn add_doc(ws: &mut Workspace, project: usize, name: String, kind: DocKind) -> u64 {
    let id = ws.next_id;
    ws.next_id += 1;
    ws.projects[project].docs.push(Document { id, name, kind });
    id
}

/// "<project stem>.<kind>", with " 2", " 3"... added while the name is taken.
fn doc_name(project: &Project, kind: &str) -> String {
    let stem = project.name.rsplit_once('.').map(|(a, _)| a).unwrap_or(&project.name);
    let base = format!("{stem}.{kind}");
    let mut name = base.clone();
    let mut n = 2;
    while project.docs.iter().any(|d| d.name == name) {
        name = format!("{base} {n}");
        n += 1;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, Pcb, Project};
    use crate::units::Nm;

    fn board(id: u64, layers: usize) -> Document {
        let pcb = Pcb {
            stackup: Stackup::with_copper_layers(layers),
            ..Default::default()
        };
        Document {
            id,
            name: format!("B{id}.PcbDoc"),
            kind: DocKind::Pcb(Box::new(pcb)),
        }
    }

    fn ws_with(docs: Vec<Document>) -> Workspace {
        Workspace {
            name: "W".into(),
            projects: vec![Project {
                next_net_no: 0,
                name: "P.PrjPcb".into(),
                variants: vec![],
                current_variant: 0,
                docs,
                variant_defs: vec![],
                net_classes: vec![],
                output_job: Default::default(),
                erc_matrix: None,
                origins: vec![],
                version: Default::default(),
                sheet_template: None,
                folder: String::new(),
                options: Default::default(),
            }],
            next_id: 100,
            format: 4,
        }
    }

    fn pcb_of(ws: &Workspace, id: u64) -> &Pcb {
        board_pcb(&ws.projects[0], id).unwrap()
    }

    fn doc_of(ws: &Workspace, id: u64) -> Stackup {
        sync::stackup_doc(&ws.projects[0], id).unwrap().clone()
    }

    fn set_board_thickness(ws: &mut Workspace, id: u64, mm: f64) {
        let p = board_pcb_mut(&mut ws.projects[0], id).unwrap();
        p.stackup
            .layers
            .iter_mut()
            .find(|l| l.kind == crate::model::StackKind::Dielectric)
            .unwrap()
            .thickness = Nm::from_mm(mm);
    }

    /// Gens as the app keeps them: a map that the test bumps by hand.
    fn gen_map(pairs: &[(u64, u64)]) -> HashMap<u64, u64> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn create_from_board_copies_the_stack_and_links_the_board() {
        let mut ws = ws_with(vec![board(1, 4)]);
        let id = create_from_board(&mut ws, 0, 1).unwrap();
        assert_eq!(doc_of(&ws, id), pcb_of(&ws, 1).stackup);
        assert_eq!(pcb_of(&ws, 1).stackup_doc, Some(id));
        assert_eq!(ws.projects[0].docs.last().unwrap().name, "P.Stackup");
        // a second create from the same (now linked) board is refused
        assert!(create_from_board(&mut ws, 0, 1).is_err());
        assert!(create_from_board(&mut ws, 0, 999).is_err());
    }

    #[test]
    fn document_edit_reaches_the_linked_board() {
        let mut ws = ws_with(vec![board(1, 2)]);
        let id = create_from_board(&mut ws, 0, 1).unwrap();
        let gens = gen_map(&[(1, 0)]);
        let gen_of = |b: u64| *gens.get(&b).unwrap_or(&0);
        let mut watch = StackWatch::default();
        watch.remember(&ws.projects[0], &gen_of);
        // edit the document (as the stack-up view would)
        match &mut ws.projects[0].docs.iter_mut().find(|d| d.id == id).unwrap().kind {
            DocKind::Stackup(s) => s.layers.iter_mut().find(|l| l.kind == crate::model::StackKind::Dielectric).unwrap().thickness = Nm::from_mm(0.5),
            _ => panic!(),
        }
        let synced = poll(&mut ws.projects[0], &watch, &gen_of, true);
        assert_eq!(synced.len(), 1);
        assert_eq!(synced[0].board, 1);
        assert!(synced[0].before.is_some(), "the board's old stack is kept for undo");
        assert_eq!(pcb_of(&ws, 1).stackup, doc_of(&ws, id));
        // nothing left to do
        assert!(poll(&mut ws.projects[0], &watch, &gen_of, true).is_empty());
    }

    #[test]
    fn board_edit_reaches_the_document_and_a_second_board() {
        let mut ws = ws_with(vec![board(1, 4), board(2, 4)]);
        let id = create_from_board(&mut ws, 0, 1).unwrap();
        link(&mut ws, 0, 2, Some(id)).unwrap();
        let mut gens = gen_map(&[(1, 0), (2, 0)]);
        let mut watch = StackWatch::default();
        {
            let gen_of = |b: u64| *gens.get(&b).unwrap_or(&0);
            watch.remember(&ws.projects[0], &gen_of);
        }
        // the Layer Stack dialog / MCP edits board 1 and bumps its counter
        set_board_thickness(&mut ws, 1, 0.3);
        *gens.get_mut(&1).unwrap() += 1;
        let gen_of = |b: u64| *gens.get(&b).unwrap_or(&0);
        let synced = poll(&mut ws.projects[0], &watch, &gen_of, true);
        assert_eq!(synced.len(), 1, "only the second board changes; the origin is already right");
        assert_eq!(synced[0].board, 2);
        assert_eq!(doc_of(&ws, id), pcb_of(&ws, 1).stackup);
        assert_eq!(pcb_of(&ws, 2).stackup, pcb_of(&ws, 1).stackup);
    }

    #[test]
    fn unlink_keeps_the_boards_copy() {
        let mut ws = ws_with(vec![board(1, 4)]);
        let id = create_from_board(&mut ws, 0, 1).unwrap();
        let before = pcb_of(&ws, 1).stackup.clone();
        link(&mut ws, 0, 1, None).unwrap();
        assert_eq!(pcb_of(&ws, 1).stackup_doc, None);
        assert_eq!(pcb_of(&ws, 1).stackup, before);
        // the document no longer reaches the board
        match &mut ws.projects[0].docs.iter_mut().find(|d| d.id == id).unwrap().kind {
            DocKind::Stackup(s) => s.layers.clear(),
            _ => panic!(),
        }
        let gens = gen_map(&[]);
        let gen_of = |b: u64| *gens.get(&b).unwrap_or(&0);
        let watch = StackWatch::default();
        assert!(poll(&mut ws.projects[0], &watch, &gen_of, true).is_empty());
        assert_eq!(pcb_of(&ws, 1).stackup, before);
    }

    #[test]
    fn preset_documents_and_bad_links_are_refused() {
        let mut ws = ws_with(vec![board(1, 4)]);
        let id = create_from_preset(&mut ws, 0, 6, 1.6, PresetKind::Standard).unwrap();
        assert_eq!(doc_of(&ws, id).copper_layers().len(), 6);
        assert!(pcb_of(&ws, 1).stackup_doc.is_none(), "a preset document links no board");
        assert!(create_from_preset(&mut ws, 0, 3, 1.6, PresetKind::Standard).is_err());
        // linking to something that is not a stack-up is refused, the board stays unlinked
        assert!(link(&mut ws, 0, 1, Some(1)).is_err());
        assert!(pcb_of(&ws, 1).stackup_doc.is_none());
        link(&mut ws, 0, 1, Some(id)).unwrap();
        assert_eq!(pcb_of(&ws, 1).stackup, doc_of(&ws, id));
    }
}
