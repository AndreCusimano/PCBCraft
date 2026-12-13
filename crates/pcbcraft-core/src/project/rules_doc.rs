//! Rules documents: a project's design rules as a document (`DocKind::Rules`) that
//! boards link to (`Pcb::rules_doc`). A linked board keeps a copy of the rules in `Pcb::rules` (so
//! DRC and every other reader keep working on the board alone). Edits go to the document and are
//! copied to every linked board ("doc wins"); unlinked boards keep their own rules.
//!
//! The functions here change data only. The app adds the undo steps (`app/view_rules.rs`).

use crate::model::{DocKind, Document, Pcb, Project, RuleSet, Workspace};

/// Index of the project that holds document `id`.
pub fn project_of(ws: &Workspace, id: u64) -> Option<usize> {
    ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == id))
}

/// The rules of a rules document `id` in `p`.
pub fn rules_of(p: &Project, id: u64) -> Option<&RuleSet> {
    p.docs.iter().find(|d| d.id == id).and_then(|d| match &d.kind {
        DocKind::Rules(r) => Some(&**r),
        _ => None,
    })
}

/// The board `id` in `p`.
pub fn board_of(p: &Project, id: u64) -> Option<&Pcb> {
    p.docs.iter().find(|d| d.id == id).and_then(|d| match &d.kind {
        DocKind::Pcb(b) => Some(&**b),
        _ => None,
    })
}

fn board_mut(p: &mut Project, id: u64) -> Option<&mut Pcb> {
    p.docs.iter_mut().find(|d| d.id == id).and_then(|d| match &mut d.kind {
        DocKind::Pcb(b) => Some(&mut **b),
        _ => None,
    })
}

/// The rules document a target's rules live in: the target itself for a rules document, the linked
/// document for a board that follows one, `None` for a board with its own rules. Errors when the
/// target is neither a board nor a rules document of `p`.
pub fn document_of(p: &Project, target: u64) -> Result<Option<u64>, String> {
    let doc = p.docs.iter().find(|d| d.id == target).ok_or("No such document in the project")?;
    match &doc.kind {
        DocKind::Rules(_) => Ok(Some(target)),
        DocKind::Pcb(b) => Ok(b.rules_doc),
        _ => Err(format!("{} is not a PCB or a rules document", doc.name)),
    }
}

/// The rules a target uses (see `document_of`): the linked or own document's, or the board's own copy.
pub fn effective(p: &Project, target: u64) -> Result<&RuleSet, String> {
    match document_of(p, target)? {
        Some(doc) => rules_of(p, doc).ok_or_else(|| "The linked rules document is missing".to_string()),
        None => Ok(&board_of(p, target).ok_or("Not a PCB")?.rules),
    }
}

/// Makes a new rules document holding `set` in project `project`; returns its id.
fn add_doc(ws: &mut Workspace, project: usize, set: RuleSet) -> Result<u64, String> {
    if project >= ws.projects.len() {
        return Err("No such project".into());
    }
    let mut n = 1;
    let name = loop {
        let name = format!("Rules{n}.RulesDoc");
        if !ws.projects.iter().flat_map(|p| p.docs.iter()).any(|d| d.name == name) {
            break name;
        }
        n += 1;
    };
    let id = ws.next_id;
    ws.next_id += 1;
    ws.projects[project].docs.push(Document {
        id,
        name,
        kind: DocKind::Rules(Box::new(set)),
    });
    Ok(id)
}

/// A new rules document holding a copy of the rules of board `board_doc` (in project `project`).
pub fn create_from_board(ws: &mut Workspace, project: usize, board_doc: u64) -> Result<u64, String> {
    let set = board_of(ws.projects.get(project).ok_or("No such project")?, board_doc)
        .ok_or("Not a PCB in that project")?
        .rules
        .clone();
    add_doc(ws, project, set)
}

/// A new rules document with the starter rules (`RuleSet::default`) in project `project`.
pub fn create_default(ws: &mut Workspace, project: usize) -> Result<u64, String> {
    add_doc(ws, project, RuleSet::default())
}

/// Copies the rules of linked boards from their documents. Returns the boards whose copy changed.
/// Called after a document edit, after linking, and after undo/redo of a board (the document wins).
pub fn sync_rules(p: &mut Project) -> Vec<u64> {
    let docs: Vec<(u64, RuleSet)> = p
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Rules(r) => Some((d.id, (**r).clone())),
            _ => None,
        })
        .collect();
    let mut changed = vec![];
    for d in p.docs.iter_mut() {
        let DocKind::Pcb(b) = &mut d.kind else { continue };
        let Some(id) = b.rules_doc else { continue };
        let Some((_, set)) = docs.iter().find(|x| x.0 == id) else { continue };
        if b.rules != *set {
            b.rules = set.clone();
            changed.push(d.id);
        }
    }
    changed
}

/// Links board `board_doc` to rules document `rules_doc` (None = unlink; the board keeps the rules it
/// has as its own copy). Linking copies the document's rules into the board. Both must be in `project`.
pub fn link(ws: &mut Workspace, project: usize, board_doc: u64, rules_doc: Option<u64>) -> Result<(), String> {
    let p = ws.projects.get_mut(project).ok_or("No such project")?;
    if let Some(r) = rules_doc {
        if rules_of(p, r).is_none() {
            return Err("Not a rules document in that project".into());
        }
    }
    board_mut(p, board_doc).ok_or("Not a PCB in that project")?.rules_doc = rules_doc;
    sync_rules(p);
    Ok(())
}

/// Runs `f` on the rules of `target` (a rules document, or a board: its linked document, else its own
/// rules). `f` works on a copy: when it fails nothing changes. Linked boards get the new rules at once.
/// Returns what `f` returned and the boards whose rules changed.
pub fn edit<R>(ws: &mut Workspace, project: usize, target: u64, f: impl FnOnce(&mut RuleSet) -> Result<R, String>) -> Result<(R, Vec<u64>), String> {
    let p = ws.projects.get_mut(project).ok_or("No such project")?;
    match document_of(p, target)? {
        Some(doc) => {
            let mut set = rules_of(p, doc).cloned().ok_or("The rules document is missing")?;
            let out = f(&mut set)?;
            if let Some(Document { kind: DocKind::Rules(r), .. }) = p.docs.iter_mut().find(|d| d.id == doc) {
                **r = set;
            }
            let changed = sync_rules(p);
            Ok((out, changed))
        }
        None => {
            let b = board_mut(p, target).ok_or("Not a PCB")?;
            let mut set = b.rules.clone();
            let out = f(&mut set)?;
            b.rules = set;
            Ok((out, vec![target]))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Rule, RuleKind, Scope};
    use crate::units::Nm;

    fn board(rules: RuleSet, rules_doc: Option<u64>) -> DocKind {
        DocKind::Pcb(Box::new(Pcb {
            rules,
            rules_doc,
            ..Pcb::default()
        }))
    }

    /// Project 0 with board 1 (own rules), board 2 (own rules), a sheet 3 and rules document 10.
    fn ws() -> Workspace {
        let mut own = RuleSet::default();
        own.rules[0].kind = RuleKind::Clearance { min: Nm::from_mm(0.15) };
        let p = Project {
            next_net_no: 0,
            name: "P.PrjPcb".into(),
            variants: vec![],
            current_variant: 0,
            docs: vec![
                Document {
                    id: 1,
                    name: "A.PcbDoc".into(),
                    kind: board(own.clone(), None),
                },
                Document {
                    id: 2,
                    name: "B.PcbDoc".into(),
                    kind: board(RuleSet::default(), None),
                },
                Document {
                    id: 3,
                    name: "S.SchDoc".into(),
                    kind: DocKind::Bom,
                },
                Document {
                    id: 10,
                    name: "Rules.RulesDoc".into(),
                    kind: DocKind::Rules(Box::new(RuleSet::default())),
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
        Workspace {
            name: "W".into(),
            projects: vec![p],
            next_id: 20,
            format: crate::model::WORKSPACE_FORMAT,
        }
    }

    fn clearance_of(ws: &Workspace, id: u64) -> Nm {
        let r = effective(&ws.projects[0], id).unwrap();
        match &r.get("Clearance").unwrap().kind {
            RuleKind::Clearance { min } => *min,
            _ => unreachable!(),
        }
    }

    #[test]
    fn create_from_board_copies_the_board_rules() {
        let mut w = ws();
        let id = create_from_board(&mut w, 0, 1).unwrap();
        assert!(id >= 20);
        assert_eq!(
            rules_of(&w.projects[0], id).unwrap().get("Clearance").unwrap().kind,
            RuleKind::Clearance { min: Nm::from_mm(0.15) }
        );
        assert!(w.projects[0].docs.last().unwrap().name.ends_with(".RulesDoc"));
        // the board itself is not linked by creating the document
        assert_eq!(board_of(&w.projects[0], 1).unwrap().rules_doc, None);
        assert!(create_from_board(&mut w, 0, 3).is_err(), "a sheet has no rules");
        assert!(create_from_board(&mut w, 5, 1).is_err(), "no such project");
    }

    #[test]
    fn create_default_holds_the_starter_rules() {
        let mut w = ws();
        let id = create_default(&mut w, 0).unwrap();
        assert_eq!(rules_of(&w.projects[0], id).unwrap(), &RuleSet::default());
        assert_ne!(create_default(&mut w, 0).unwrap(), id);
    }

    #[test]
    fn link_copies_the_document_into_the_board_and_unlink_keeps_the_copy() {
        let mut w = ws();
        let doc = create_default(&mut w, 0).unwrap();
        link(&mut w, 0, 1, Some(doc)).unwrap();
        assert_eq!(board_of(&w.projects[0], 1).unwrap().rules_doc, Some(doc));
        assert_eq!(clearance_of(&w, 1), Nm::from_mm(0.2), "the board takes the document's rules");
        link(&mut w, 0, 1, None).unwrap();
        assert_eq!(board_of(&w.projects[0], 1).unwrap().rules_doc, None);
        assert_eq!(clearance_of(&w, 1), Nm::from_mm(0.2));
        assert!(link(&mut w, 0, 1, Some(3)).is_err(), "a sheet is not a rules document");
        assert!(link(&mut w, 0, 9, Some(doc)).is_err(), "no such board");
    }

    #[test]
    fn document_edit_reaches_every_linked_board_and_not_the_others() {
        let mut w = ws();
        link(&mut w, 0, 1, Some(10)).unwrap();
        link(&mut w, 0, 2, Some(10)).unwrap();
        let (_, changed) = edit(&mut w, 0, 10, |r| {
            r.set_enabled("Width", false)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(changed, vec![1, 2]);
        assert!(!board_of(&w.projects[0], 2).unwrap().rules.get("Width").unwrap().enabled);
        assert!(!board_of(&w.projects[0], 1).unwrap().rules.get("Width").unwrap().enabled);
        // a second identical edit changes nothing
        let (_, changed) = edit(&mut w, 0, 10, |r| r.set_enabled("Width", false)).unwrap();
        assert!(changed.is_empty());
    }

    #[test]
    fn board_edit_of_a_linked_board_goes_to_the_document_and_the_other_board() {
        let mut w = ws();
        let doc = create_default(&mut w, 0).unwrap();
        link(&mut w, 0, 1, Some(doc)).unwrap();
        link(&mut w, 0, 2, Some(doc)).unwrap();
        let rule = Rule {
            name: "Keep out clearance".into(),
            enabled: true,
            priority: 1,
            scope: Scope::Net("GND".into()),
            scope2: Scope::All,
            kind: RuleKind::Clearance { min: Nm::from_mm(0.4) },
        };
        let (_, changed) = edit(&mut w, 0, 1, |r| r.add(rule.clone())).unwrap();
        assert_eq!(changed, vec![1, 2]);
        assert!(
            rules_of(&w.projects[0], doc).unwrap().get("Keep out clearance").is_some(),
            "the document holds the new rule"
        );
        assert!(
            board_of(&w.projects[0], 2).unwrap().rules.get("Keep out clearance").is_some(),
            "the other board follows"
        );
    }

    #[test]
    fn unlinked_board_edit_stays_on_the_board() {
        let mut w = ws();
        let doc = create_default(&mut w, 0).unwrap();
        let (_, changed) = edit(&mut w, 0, 1, |r| r.set_enabled("Width", false)).unwrap();
        assert_eq!(changed, vec![1]);
        assert!(!board_of(&w.projects[0], 1).unwrap().rules.get("Width").unwrap().enabled);
        assert!(rules_of(&w.projects[0], doc).unwrap().get("Width").unwrap().enabled);
    }

    #[test]
    fn failed_edit_changes_nothing() {
        let mut w = ws();
        let doc = create_default(&mut w, 0).unwrap();
        link(&mut w, 0, 1, Some(doc)).unwrap();
        let before = all_rule_sets(&w);
        let r = edit(&mut w, 0, 1, |r| {
            r.set_enabled("Width", false)?;
            r.set_enabled("No such rule", false)
        });
        assert!(r.is_err());
        assert_eq!(all_rule_sets(&w), before);
    }

    #[test]
    fn sync_after_board_history_restores_the_document_rules() {
        let mut w = ws();
        let doc = create_default(&mut w, 0).unwrap();
        link(&mut w, 0, 1, Some(doc)).unwrap();
        // a board snapshot taken before a document edit holds the old rules
        let old_board = board_of(&w.projects[0], 1).unwrap().clone();
        edit(&mut w, 0, doc, |r| r.set_enabled("Width", false)).unwrap();
        // undoing on the board puts the old copy back; the document wins again
        if let Some(d) = w.projects[0].docs.iter_mut().find(|d| d.id == 1) {
            d.kind = DocKind::Pcb(Box::new(old_board));
        }
        assert_eq!(sync_rules(&mut w.projects[0]), vec![1]);
        assert!(
            !rules_of(&w.projects[0], doc).unwrap().get("Width").unwrap().enabled,
            "the document keeps its edit"
        );
        assert!(
            !board_of(&w.projects[0], 1).unwrap().rules.get("Width").unwrap().enabled,
            "the board follows the document"
        );
    }
}

/// Every rule set of the workspace (documents and board copies), for "nothing changed" checks.
#[cfg(test)]
fn all_rule_sets(ws: &Workspace) -> Vec<RuleSet> {
    let mut out = vec![];
    for d in ws.projects.iter().flat_map(|p| p.docs.iter()) {
        match &d.kind {
            DocKind::Rules(r) => out.push((**r).clone()),
            DocKind::Pcb(b) => out.push(b.rules.clone()),
            _ => {}
        }
    }
    out
}
