//! What the schematic part Properties need from the app: the footprints of the selected part (for the
//! 2D and 3D previews), the library folder of the 3D models, and the purchase links of its component, which
//! live in the project copy of the component's library entry (`ProjectLibrary::components`).

use super::*;
use crate::sheet::props_part::footprint_names;
use crate::sheet::Sel;

impl WorkbenchApp {
    /// Called before the Properties of the schematic `id` are drawn: writes back the links the Properties
    /// changed last frame to the project copy of the component, then sets what the Properties show.
    pub(super) fn part_props_feed(&mut self, id: u64) {
        self.state(id);
        // The part shown: the first part of the selection (the primary one of a single selection).
        let part = self.states.get(&id).and_then(|s| {
            crate::sheet::selection::current(&s.sheet).iter().find_map(|x| match x {
                Sel::Part(i) | Sel::PartText(i, _) => Some(*i),
                _ => None,
            })
        });
        let edit = self.states.get_mut(&id).and_then(|s| s.sheet.links_edit.take());
        let Some(Document {
            kind: DocKind::Sheet(sheet), ..
        }) = find_doc(&self.ws, id)
        else {
            return;
        };
        let picked = part.and_then(|i| sheet.parts.get(i));
        let comp = picked.map(|p| p.component.clone()).unwrap_or_default();
        let project = project_of(&self.ws, id);
        let lib_doc = project.and_then(|pi| crate::project::lookup::project_library_doc(&self.ws.projects[pi]));
        // The footprints the part offers: the project library copy of its component, else the system library,
        // else the built-in ones (see `footprint_names`).
        let project_comps: &[crate::library::LibComponent] = match lib_doc.and_then(|l| find_doc(&self.ws, l)) {
            Some(Document { kind: DocKind::Library(l), .. }) => &l.components,
            _ => &[],
        };
        let names = picked.map(|p| footprint_names(p, project_comps, &self.lib.items)).unwrap_or_default();
        // Write-back: the project copy of the component (the copy then reads as "Local edits").
        if let (Some(links), Some(lib_id), false) = (edit, lib_doc, comp.is_empty()) {
            let mut written = false;
            if let Some(Document { kind: DocKind::Library(l), .. }) = find_doc_mut(&mut self.ws, lib_id) {
                if let Some(c) = l.components.iter_mut().find(|c| c.name == comp) {
                    c.links = links;
                    written = true;
                }
            }
            if written {
                self.state(lib_id).modified = true;
            }
        }
        // What the Properties show: the links of the project copy, the footprints of the part in the libraries.
        let links = match (comp.is_empty(), lib_doc.and_then(|l| find_doc(&self.ws, l))) {
            (false, Some(Document { kind: DocKind::Library(l), .. })) => {
                l.components.iter().find(|c| c.name == comp).map(|c| c.links.clone()).unwrap_or_default()
            }
            _ => vec![],
        };
        let project_fps: Vec<FootprintDef> = match lib_doc.and_then(|l| find_doc(&self.ws, l)) {
            Some(Document { kind: DocKind::Library(l), .. }) => l.footprints.clone(),
            _ => vec![],
        };
        // The preview: the project library's footprint, the system library's, else a copy a board of the project keeps.
        let board_fp = |n: &str| {
            project.and_then(|pi| {
                self.ws.projects[pi].docs.iter().find_map(|d| match &d.kind {
                    DocKind::Pcb(b) => b.fp_defs.get(n).cloned(),
                    _ => None,
                })
            })
        };
        let defs: Vec<Option<FootprintDef>> = names
            .iter()
            .map(|n| {
                project_fps
                    .iter()
                    .find(|d| &d.name == n)
                    .cloned()
                    .or_else(|| self.lib.footprint(n))
                    .or_else(|| board_fp(n))
            })
            .collect();
        let lib_dir = self.lib.file().parent().map(|d| d.to_path_buf());
        // Where the component comes from: the project library copy, the system library, or neither.
        let plib_names: Vec<String> = match lib_doc.and_then(|l| find_doc(&self.ws, l)) {
            Some(Document { kind: DocKind::Library(l), .. }) => l.components.iter().map(|c| c.name.clone()).collect(),
            _ => vec![],
        };
        let sys_names: Vec<String> = self.lib.items.iter().map(|c| c.name.clone()).collect();
        let plib_refs: Vec<&str> = plib_names.iter().map(String::as_str).collect();
        let sys_refs: Vec<&str> = sys_names.iter().map(String::as_str).collect();
        let source = crate::sheet::replace::source_of(&comp, &plib_refs, &sys_refs);
        if let Some(st) = self.states.get_mut(&id) {
            st.sheet.fp_defs = defs;
            st.sheet.fp_names = names;
            st.sheet.lib_dir = lib_dir;
            st.sheet.comp_links = links;
            st.sheet.part_source = source;
        }
    }
}
