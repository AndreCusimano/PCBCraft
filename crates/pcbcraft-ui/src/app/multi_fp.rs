//! The app side of the board's multi-footprint Properties (`pcb::props_multi`): what the form is fed before it
//! is drawn (the footprints the shared library component offers, each footprint's BOM type) and the changes it
//! asks for (switch the footprint, set the type). A change runs over every selected footprint and takes one
//! undo step on each document it touches.

use super::*;
use crate::pcb::props_multi::{FpFeed, FpRequest};

impl WorkbenchApp {
    /// The feed of the multi form of board `id` (empty unless several footprints are selected).
    pub(super) fn board_multi_fp_feed(&self, id: u64) -> FpFeed {
        let mut feed = FpFeed::default();
        let (Some(pi), Some(st)) = (project_of(&self.ws, id), self.states.get(&id)) else {
            return feed;
        };
        let Some(Document { kind: DocKind::Pcb(b), .. }) = find_doc(&self.ws, id) else {
            return feed;
        };
        if st.pcb.multi.len() < 2 {
            return feed;
        }
        let fps: Vec<&Footprint> = st
            .pcb
            .multi
            .iter()
            .filter_map(|s| if let crate::pcb::PcbSel::Fp(i) = s { b.footprints.get(*i) } else { None })
            .collect();
        if fps.len() != st.pcb.multi.len() {
            return feed;
        }
        feed.types = fps
            .iter()
            .map(|f| (f.uid, crate::library_ops::footprint_bom_type(&self.ws.projects[pi], id, f.uid)))
            .collect();
        let comp = &fps[0].component;
        if !comp.is_empty() && fps.iter().all(|f| f.component == *comp) {
            feed.choices = crate::project::lookup::component(self.ws.projects.get(pi), &self.lib, comp)
                .map(|c| c.footprints)
                .unwrap_or_default();
        }
        feed
    }

    /// Runs a request of the multi form of board `id`: every footprint of the request changes, and each
    /// document that changed gets one undo step with its state from before the whole request.
    pub(super) fn run_multi_fp_request(&mut self, id: u64, req: FpRequest) {
        let Some(pi) = project_of(&self.ws, id) else { return };
        let before: Vec<(u64, DocKind)> = self.ws.projects[pi]
            .docs
            .iter()
            .filter(|d| matches!(d.kind, DocKind::Pcb(_) | DocKind::Sheet(_)))
            .map(|d| (d.id, d.kind.clone()))
            .collect();
        let mut touched: Vec<u64> = vec![];
        let mut errors: Vec<String> = vec![];
        match &req {
            FpRequest::Footprint(uids, name) => {
                let Some(def) = crate::project::lookup::footprint(self.ws.projects.get(pi), &self.lib, name) else {
                    self.status = format!("{name} is not in the library");
                    return;
                };
                for uid in uids {
                    match crate::library_ops::switch_footprint(&mut self.ws.projects[pi], id, *uid, def.clone()) {
                        Ok(sheet) => touched.extend(std::iter::once(id).chain(sheet)),
                        Err(e) => errors.push(e),
                    }
                }
            }
            FpRequest::Type(uids, ty) => {
                for uid in uids {
                    match crate::library_ops::set_footprint_bom_type(&mut self.ws.projects[pi], id, *uid, *ty) {
                        Ok(Some(sheet)) => touched.push(sheet),
                        Ok(None) => {}
                        Err(e) => errors.push(e),
                    }
                }
            }
        }
        touched.sort_unstable();
        touched.dedup();
        for (doc, kind) in before.into_iter().filter(|(d, _)| touched.contains(d)) {
            let st = self.state(doc);
            match &kind {
                DocKind::Sheet(s) => crate::sheet::push_undo(s, &mut st.sheet),
                DocKind::Pcb(p) => crate::pcb::push_undo(p, &mut st.pcb),
                _ => {}
            }
            st.modified = true;
            st.pcb.edit_gen += 1;
        }
        if let Some(st) = self.states.get_mut(&id) {
            st.pcb.edit_gen += 1;
        }
        self.uids_dirty = true;
        self.status = match (&req, errors.first()) {
            (_, Some(e)) => e.clone(),
            (FpRequest::Footprint(u, n), None) => format!("Footprint set to {n} on {} components", u.len()),
            (FpRequest::Type(u, t), None) => format!("Type set to {} on {} components", t.label(), u.len()),
        };
    }
}
