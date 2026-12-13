//! Display settings saved with their document: a board's View Configuration, layer bar and view options
//! (`Pcb::view`) and a sheet's Object Visibility (`Sheet::view`). The editors keep working on their state
//! (`PcbState`, `SheetState`); once a frame `sync_view_settings` puts a document's saved settings into a new
//! state, and copies changed settings back into the document, marking it modified (they are saved with the
//! project). Undo does not change them: an undone board's old settings are
//! replaced by the state's on the next frame.

use super::*;
use crate::model::view_settings::{PcbView, SheetView};
use crate::pcb::obj_kind as pk;
use crate::sheet::obj_kind as sk;

fn rgba(c: egui::Color32) -> [u8; 4] {
    c.to_array()
}

fn color(c: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_premultiplied(c[0], c[1], c[2], c[3])
}

/// The settings of a board editor state.
pub(crate) fn pcb_view(st: &PcbState) -> PcbView {
    let mut visible: Vec<(Layer, bool)> = st.visible.iter().map(|(l, v)| (*l, *v)).collect();
    visible.sort();
    let mut colors: Vec<(Layer, [u8; 4])> = st.colors.iter().map(|(l, c)| (*l, rgba(*c))).collect();
    colors.sort();
    PcbView {
        visible,
        colors,
        layer: Some(st.layer),
        obj_vis: st.obj_vis.to_vec(),
        obj_alpha: st.obj_alpha.to_vec(),
        body_vis: st.body_vis,
        body_colors: Some([rgba(st.body_colors[0]), rgba(st.body_colors[1])]),
        single_layer: st.single_layer,
        show_all_layers: st.show_all_layers,
        pad_numbers: st.pad_numbers,
        show_origin: st.show_origin,
        show_grid: st.show_grid,
        show_ratsnest: st.show_ratsnest,
        show_violations: st.show_violations,
        view3d: st.view3d,
        flip: st.flip,
    }
}

/// Puts saved settings into a board editor state (lists of another length, from another build, fill what they can).
pub(crate) fn apply_pcb_view(st: &mut PcbState, v: &PcbView) {
    st.visible = v.visible.iter().copied().collect();
    st.colors = v.colors.iter().map(|(l, c)| (*l, color(*c))).collect();
    if let Some(l) = v.layer {
        st.layer = l;
    }
    for (d, s) in st.obj_vis.iter_mut().zip(&v.obj_vis) {
        *d = *s;
    }
    for (d, s) in st.obj_alpha.iter_mut().zip(&v.obj_alpha) {
        *d = s.clamp(0.0, 1.0);
    }
    st.body_vis = v.body_vis;
    if let Some([t, b]) = v.body_colors {
        st.body_colors = [color(t), color(b)];
    }
    st.single_layer = v.single_layer;
    st.show_all_layers = v.show_all_layers;
    st.pad_numbers = v.pad_numbers;
    st.show_origin = v.show_origin;
    st.show_grid = v.show_grid;
    st.show_ratsnest = v.show_ratsnest;
    st.show_violations = v.show_violations;
    st.view3d = v.view3d;
    st.flip = v.flip;
}

pub(crate) fn sheet_view(st: &SheetState) -> SheetView {
    SheetView { obj_vis: st.vis.to_vec() }
}

pub(crate) fn apply_sheet_view(st: &mut SheetState, v: &SheetView) {
    for (d, s) in st.vis.iter_mut().zip(&v.obj_vis) {
        *d = *s;
    }
}

// Both editors' kinds lists are fixed-size arrays; the saved lists are matched against them.
const _: () = assert!(pk::KINDS > 0 && sk::KINDS > 0);

/// One document's sync. `loaded` says whether the state already holds the document's settings.
/// Returns true when the document's settings changed (it must be marked modified).
pub(crate) fn sync_doc(kind: &mut DocKind, st: &mut DocState) -> bool {
    match kind {
        DocKind::Pcb(p) => {
            if !st.view_loaded {
                st.view_loaded = true;
                match &p.view {
                    Some(v) => apply_pcb_view(&mut st.pcb, v),
                    None => p.view = Some(pcb_view(&st.pcb)),
                }
                return false;
            }
            let v = pcb_view(&st.pcb);
            if p.view.as_ref() != Some(&v) {
                p.view = Some(v);
                return true;
            }
            false
        }
        DocKind::Sheet(s) => {
            if !st.view_loaded {
                st.view_loaded = true;
                match &s.view {
                    Some(v) => apply_sheet_view(&mut st.sheet, v),
                    None => s.view = Some(sheet_view(&st.sheet)),
                }
                return false;
            }
            let v = sheet_view(&st.sheet);
            if s.view.as_ref() != Some(&v) {
                s.view = Some(v);
                return true;
            }
            false
        }
        _ => false,
    }
}

impl WorkbenchApp {
    /// Keeps the open documents' saved display settings and their editor states equal (see the module notes).
    pub(super) fn sync_view_settings(&mut self) {
        let ids: Vec<u64> = self.states.keys().copied().collect();
        for id in ids {
            let Some(st) = self.states.get_mut(&id) else { continue };
            let Some(d) = find_doc_mut(&mut self.ws, id) else { continue };
            if sync_doc(&mut d.kind, st) {
                st.modified = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board_doc() -> Document {
        Document {
            id: 7,
            name: "Board".into(),
            kind: DocKind::Pcb(Box::default()),
        }
    }

    #[test]
    fn board_settings_round_trip_through_json() {
        let mut doc = board_doc();
        let mut st = DocState::new();
        assert!(!sync_doc(&mut doc.kind, &mut st), "the first sync only loads");
        // Polygons at 50 %, the assembly layer hidden, single-layer mode and the 3D view.
        st.pcb.obj_alpha[3] = 0.5;
        st.pcb.visible.insert(Layer::TopOverlay, false);
        st.pcb.single_layer = true;
        st.pcb.view3d = true;
        st.pcb.body_vis = [false, true];
        st.pcb.obj_vis[1] = false;
        assert!(sync_doc(&mut doc.kind, &mut st), "a change marks the board modified");
        assert!(!sync_doc(&mut doc.kind, &mut st), "no change, nothing to mark");
        let text = serde_json::to_string(&doc.kind).unwrap();
        let mut back: DocKind = serde_json::from_str(&text).unwrap();
        let mut st2 = DocState::new();
        assert!(!sync_doc(&mut back, &mut st2));
        assert_eq!(st2.pcb.obj_alpha[3], 0.5);
        assert!(!st2.pcb.is_visible(Layer::TopOverlay));
        assert!(st2.pcb.single_layer && st2.pcb.view3d);
        assert_eq!(st2.pcb.body_vis, [false, true]);
        assert!(!st2.pcb.obj_vis[1]);
        assert_eq!(pcb_view(&st2.pcb), pcb_view(&st.pcb));
    }

    #[test]
    fn board_settings_survive_saving_and_reopening_the_project() {
        use crate::project::files::{load_any, save_layout};
        let dir = std::env::temp_dir().join(format!("pcbcraft-view-persist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ws = crate::model::demo_workspace();
        ws.format = crate::model::WORKSPACE_FORMAT;
        let doc = ws
            .projects
            .iter_mut()
            .flat_map(|p| p.docs.iter_mut())
            .find(|d| matches!(d.kind, DocKind::Pcb(_)))
            .unwrap();
        let id = doc.id;
        let mut st = DocState::new();
        sync_doc(&mut doc.kind, &mut st);
        st.pcb.obj_alpha[5] = 0.5;
        st.pcb.visible.insert(Layer::Mechanical(13), false);
        st.pcb.show_ratsnest = false;
        assert!(sync_doc(&mut doc.kind, &mut st));
        let group = dir.join("Group.DsnWrk");
        save_layout(&group, &ws, &|_| true, true).unwrap();
        let mut loaded = load_any(&group).unwrap().ws;
        let doc = loaded.projects.iter_mut().flat_map(|p| p.docs.iter_mut()).find(|d| d.id == id).unwrap();
        let mut st2 = DocState::new();
        sync_doc(&mut doc.kind, &mut st2);
        assert_eq!(pcb_view(&st2.pcb), pcb_view(&st.pcb));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_board_without_settings_opens_with_defaults() {
        let mut kind: DocKind = serde_json::from_str(&serde_json::to_string(&board_doc().kind).unwrap()).unwrap();
        if let DocKind::Pcb(p) = &mut kind {
            assert!(p.view.is_none(), "a board without settings writes none");
        }
        let mut st = DocState::new();
        assert!(!sync_doc(&mut kind, &mut st), "opening an old board does not mark it modified");
        assert_eq!(pcb_view(&st.pcb), pcb_view(&PcbState::new()));
    }

    #[test]
    fn sheet_object_visibility_round_trips() {
        let mut kind = DocKind::Sheet(Default::default());
        let mut st = DocState::new();
        sync_doc(&mut kind, &mut st);
        st.sheet.vis[0] = false;
        assert!(sync_doc(&mut kind, &mut st));
        let mut back: DocKind = serde_json::from_str(&serde_json::to_string(&kind).unwrap()).unwrap();
        let mut st2 = DocState::new();
        sync_doc(&mut back, &mut st2);
        assert!(!st2.sheet.vis[0]);
    }

    #[test]
    fn saved_lists_of_another_length_fill_what_they_can() {
        let mut st = PcbState::new();
        let v = PcbView {
            obj_vis: vec![false],
            obj_alpha: vec![0.3; 40],
            ..Default::default()
        };
        apply_pcb_view(&mut st, &v);
        assert!(!st.obj_vis[0] && st.obj_vis[1]);
        assert_eq!(st.obj_alpha[pk::KINDS - 1], 0.3);
    }
}
