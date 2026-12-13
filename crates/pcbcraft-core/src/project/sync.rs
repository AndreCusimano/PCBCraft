//! Boards follow the project's stack-up and rules documents when linked (`Pcb::stackup_doc`,
//! `Pcb::rules_doc`). The board keeps a copy (`Pcb::stackup`, `Pcb::rules`) so every existing
//! function keeps reading the board alone; `sync_project` refreshes the copies from the documents.

use crate::model::{DocKind, Pcb, Project, RuleSet, Stackup};

/// The stack-up document with id `id` in `project`.
pub fn stackup_doc(project: &Project, id: u64) -> Option<&Stackup> {
    project.docs.iter().find(|d| d.id == id).and_then(|d| match &d.kind {
        DocKind::Stackup(s) => Some(&**s),
        _ => None,
    })
}

/// The rules document with id `id` in `project`.
pub fn rules_doc(project: &Project, id: u64) -> Option<&RuleSet> {
    project.docs.iter().find(|d| d.id == id).and_then(|d| match &d.kind {
        DocKind::Rules(r) => Some(&**r),
        _ => None,
    })
}

/// The stack-up a board uses: its linked document's when there is one, else its own.
pub fn effective_stackup<'a>(project: &'a Project, pcb: &'a Pcb) -> &'a Stackup {
    pcb.stackup_doc.and_then(|id| stackup_doc(project, id)).unwrap_or(&pcb.stackup)
}

/// The rules a board uses: its linked document's when there is one, else its own.
pub fn effective_rules<'a>(project: &'a Project, pcb: &'a Pcb) -> &'a RuleSet {
    pcb.rules_doc.and_then(|id| rules_doc(project, id)).unwrap_or(&pcb.rules)
}

/// Copies the linked documents into every linked board of `project` whose copy differs.
/// Returns the ids of the boards that changed (callers bump their edit counters / mark them modified).
pub fn sync_project(project: &mut Project) -> Vec<u64> {
    let stacks: Vec<(u64, Stackup)> = project
        .docs
        .iter()
        .filter_map(|d| {
            if let DocKind::Stackup(s) = &d.kind {
                Some((d.id, (**s).clone()))
            } else {
                None
            }
        })
        .collect();
    let rules: Vec<(u64, RuleSet)> = project
        .docs
        .iter()
        .filter_map(|d| if let DocKind::Rules(r) = &d.kind { Some((d.id, (**r).clone())) } else { None })
        .collect();
    let mut changed = vec![];
    for d in project.docs.iter_mut() {
        let DocKind::Pcb(p) = &mut d.kind else { continue };
        let mut ch = false;
        if let Some(s) = p.stackup_doc.and_then(|id| stacks.iter().find(|x| x.0 == id)) {
            if p.stackup != s.1 {
                p.stackup = s.1.clone();
                ch = true;
            }
        }
        if let Some(r) = p.rules_doc.and_then(|id| rules.iter().find(|x| x.0 == id)) {
            if p.rules != r.1 {
                p.rules = r.1.clone();
                ch = true;
            }
        }
        if ch {
            changed.push(d.id);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, Project};

    #[test]
    fn linked_board_takes_the_document_stack() {
        let doc_stack = Stackup::with_copper_layers(4);
        let pcb = Pcb {
            stackup_doc: Some(7),
            ..Default::default()
        };
        let mut p = Project {
            next_net_no: 0,
            name: "P.PrjPcb".into(),
            variants: vec![],
            current_variant: 0,
            docs: vec![
                Document {
                    id: 7,
                    name: "P.Stackup".into(),
                    kind: DocKind::Stackup(Box::new(doc_stack.clone())),
                },
                Document {
                    id: 8,
                    name: "P.PcbDoc".into(),
                    kind: DocKind::Pcb(Box::new(pcb)),
                },
            ],
            variant_defs: vec![],
            net_classes: vec![],
            output_job: Default::default(),
            erc_matrix: None,
            origins: vec![],
            version: Default::default(),
            sheet_template: None,
            folder: String::new(),
            options: Default::default(),
        };
        assert_eq!(sync_project(&mut p), vec![8]);
        let DocKind::Pcb(b) = &p.docs[1].kind else { panic!() };
        assert_eq!(b.stackup, doc_stack);
        assert!(sync_project(&mut p).is_empty());
    }
}
