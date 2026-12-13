//! Tools > Place Selected Components. The footprints linked to
//! the selected schematic components (or the footprints already selected on the board) are queued and
//! attached to the cursor one by one: see `pcb::reposition` for the run itself.

use super::*;
use crate::pcb::{reposition, selection as pcb_selection, PcbSel, PcbTool};

impl WorkbenchApp {
    /// Starts a run over the selected components. The board is the active one, or the project's first
    /// board when a schematic is active. Board footprints already selected are used first; otherwise the
    /// schematic selection of the project's sheets (linked by uid, then designator) picks the footprints.
    pub(super) fn place_selected_components(&mut self) {
        let Some(id) = self.active else { return };
        let Some(pi) = project_of(&self.ws, id) else { return };
        let is_pcb = matches!(find_doc(&self.ws, id).map(|x| &x.kind), Some(DocKind::Pcb(_)));
        let pcb_id = if is_pcb {
            id
        } else {
            match self.ws.projects[pi].docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))) {
                Some(d) => d.id,
                None => {
                    self.status = "The project has no board to place the components on".into();
                    return;
                }
            }
        };
        let board_sel: Vec<usize> = self
            .states
            .get(&pcb_id)
            .map(|st| pcb_selection::selected(&st.pcb))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|s| match s {
                PcbSel::Fp(i) => Some(i),
                _ => None,
            })
            .collect();
        let idx: Vec<usize> = if !board_sel.is_empty() {
            board_sel
        } else {
            let sheets: Vec<u64> = self.ws.projects[pi]
                .docs
                .iter()
                .filter(|d| matches!(d.kind, DocKind::Sheet(_)))
                .map(|d| d.id)
                .collect();
            let items: Vec<(u64, String)> = sheets.into_iter().flat_map(|s| self.cross_items(s)).collect();
            self.cross_match(pcb_id, &items)
        };
        let Some(doc_name) = find_doc(&self.ws, pcb_id).map(|d| d.name.clone()) else {
            return;
        };
        let (queue, locked) = match find_doc(&self.ws, pcb_id) {
            Some(Document { kind: DocKind::Pcb(pcb), .. }) => reposition::queue_for(pcb, &idx),
            _ => return,
        };
        if queue.is_empty() && locked.is_empty() {
            self.status = "No footprint on the board is linked to the selected components".into();
            return;
        }
        self.open_doc(pcb_id);
        if !locked.is_empty() {
            let text = format!("Locked, not placed: {}", locked.join(", "));
            self.add_message(MsgClass::Warning, &doc_name, "Place Selected Components", text, Some(pcb_id));
        }
        if queue.is_empty() {
            return;
        }
        self.state(pcb_id);
        let st = self.states.get_mut(&pcb_id).unwrap();
        let Some(Document { kind: DocKind::Pcb(pcb), .. }) = find_doc_mut(&mut self.ws, pcb_id) else {
            return;
        };
        st.pcb.set_tool(PcbTool::Select);
        if reposition::start(pcb, &mut st.pcb, queue) == 0 {
            self.status = "Nothing to place".into();
            return;
        }
        st.pcb.edit_gen += 1;
    }
}
