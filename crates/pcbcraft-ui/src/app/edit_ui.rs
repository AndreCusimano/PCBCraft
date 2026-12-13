//! Edit commands that run the cores of `edit_ops` and `board` on the active document, from the Edit menu and
//! its dialogs: Align, Slice Tracks, Find Similar Objects and Selection Memory. They do what the MCP tools do
//! (`mcp_align.rs`, `mcp_similar.rs`, `mcp_tracks.rs`), each as one undo step.

use super::*;
use crate::edit_ops::align::{self, AlignOp};
use crate::edit_ops::similar::{self as sim};
use crate::model::BoardItem;
use crate::pcb::PcbSel;
use crate::sheet::Sel;
use crate::units::pt_from_mm_f32;

/// The board object a selection entry stands for in the item-based cores. A footprint stands for its first pad
/// (Find Similar) or for all its pads (`items_of_board`).
pub(super) fn board_item_of(sel: PcbSel) -> Option<BoardItem> {
    Some(match sel {
        PcbSel::Fp(fp) | PcbSel::FpDesignator(fp) => BoardItem::Pad { fp, pad: 0 },
        PcbSel::Pad(fp, pad) => BoardItem::Pad { fp, pad },
        PcbSel::Track(track) => BoardItem::TrackSeg { track, seg: 0 },
        PcbSel::TrackSeg(track, seg) => BoardItem::TrackSeg { track, seg },
        PcbSel::Via(i) => BoardItem::Via(i),
        PcbSel::Arc(i) => BoardItem::Arc(i),
        PcbSel::Fill(i) => BoardItem::Fill(i),
        PcbSel::Region(i) => BoardItem::Region(i),
        PcbSel::Pour(i) => BoardItem::Pour(i),
        PcbSel::Text(i) => BoardItem::Text(i),
        PcbSel::Line(i) => BoardItem::Line(i),
        PcbSel::KeepOut(i) => BoardItem::KeepOut(i),
        _ => return None,
    })
}

/// The selection entry a board object is shown as (a pad selects its footprint).
pub(super) fn sel_of_item(item: BoardItem) -> Option<PcbSel> {
    Some(match item {
        BoardItem::Pad { fp, .. } => PcbSel::Fp(fp),
        BoardItem::TrackSeg { track, seg } => PcbSel::TrackSeg(track, seg),
        BoardItem::Via(i) => PcbSel::Via(i),
        BoardItem::Arc(i) => PcbSel::Arc(i),
        BoardItem::Fill(i) => PcbSel::Fill(i),
        BoardItem::Region(i) => PcbSel::Region(i),
        BoardItem::Pour(i) => PcbSel::Pour(i),
        BoardItem::Text(i) => PcbSel::Text(i),
        BoardItem::Line(i) => PcbSel::Line(i),
        BoardItem::KeepOut(i) => PcbSel::KeepOut(i),
        BoardItem::Outline => return None,
    })
}

/// Every board object a selection entry covers, as text for selection memory: a footprint gives all its pads.
fn items_of_board(pcb: &Pcb, sel: PcbSel) -> Vec<String> {
    let items: Vec<BoardItem> = match sel {
        PcbSel::Fp(fp) | PcbSel::FpDesignator(fp) => {
            let n = pcb.footprints.get(fp).and_then(|f| pcb.fp_defs.get(&f.footprint)).map_or(0, |d| d.pads.len());
            (0..n).map(|pad| BoardItem::Pad { fp, pad }).collect()
        }
        other => board_item_of(other).into_iter().collect(),
    };
    items.into_iter().filter_map(|i| sim::describe_board_item(pcb, i)).collect()
}

/// Adds `s` to a selection list unless it is there already.
fn push_unique(out: &mut Vec<PcbSel>, s: PcbSel) {
    if !out.contains(&s) {
        out.push(s);
    }
}

impl WorkbenchApp {
    /// Edit > Align > ...: aligns or distributes the selected footprints (board) or parts (schematic).
    pub(super) fn align_selected(&mut self, op: AlignOp) {
        let mut msg = String::new();
        if self.kind_tag() == 2 {
            self.with_pcb(|pcb, st| {
                let des: Vec<String> = pcb::selection::selected(st)
                    .into_iter()
                    .filter_map(|s| match s {
                        PcbSel::Fp(i) => pcb.footprints.get(i).map(|f| f.designator.clone()),
                        _ => None,
                    })
                    .collect();
                if des.len() < 2 {
                    msg = "Select two or more components to align".into();
                    return false;
                }
                let before = pcb.clone();
                match align::align_footprints(pcb, &des, op) {
                    Ok(n) => {
                        st.undo.push(before);
                        st.redo.clear();
                        msg = format!("Aligned {} components ({n} moved)", des.len());
                        true
                    }
                    Err(e) => {
                        *pcb = before;
                        msg = e;
                        false
                    }
                }
            });
        } else if self.kind_tag() == 1 {
            self.with_sheet(|sheet, st| {
                let sels: Vec<Sel> = if st.multi.is_empty() { vec![st.sel] } else { st.multi.clone() };
                let des: Vec<String> = sels
                    .into_iter()
                    .filter_map(|s| match s {
                        Sel::Part(i) => sheet.parts.get(i).map(|p| p.designator.clone()),
                        _ => None,
                    })
                    .collect();
                if des.len() < 2 {
                    msg = "Select two or more parts to align".into();
                    return false;
                }
                let before = sheet.clone();
                match align::align_parts(sheet, &des, op) {
                    Ok(n) => {
                        st.undo.push(before);
                        st.redo.clear();
                        msg = format!("Aligned {} parts ({n} moved)", des.len());
                        true
                    }
                    Err(e) => {
                        *sheet = before;
                        msg = e;
                        false
                    }
                }
            });
        }
        if !msg.is_empty() {
            self.status = msg;
        }
    }

    /// Edit > Slice Tracks: cuts every track crossed by the line from (x1, y1) to (x2, y2) mm (one undo step).
    pub(super) fn slice_tracks_at(&mut self, pts: [f32; 4]) -> Result<usize, String> {
        let mut out: Result<usize, String> = Err("Slice Tracks works on a PCB".into());
        self.with_pcb(|pcb, st| {
            let before = pcb.clone();
            let a = pt_from_mm_f32([pts[0], pts[1]]);
            let b = pt_from_mm_f32([pts[2], pts[3]]);
            let n = crate::board::edit_tracks::slice_tracks(pcb, a, b);
            if n > 0 {
                st.undo.push(before);
                st.redo.clear();
                out = Ok(n);
                true
            } else {
                out = Ok(0);
                false
            }
        });
        out
    }

    /// Edit > Selection Memory > Store: the selection goes to `slot` (1 to 8) of the active document.
    pub(super) fn selection_store(&mut self, slot: usize) {
        let Some(id) = self.active else { return };
        let mut res: Result<(), String> = Err("Nothing selected".into());
        let mut count = 0;
        if self.kind_tag() == 2 {
            self.with_pcb(|pcb, st| {
                let items: Vec<String> = pcb::selection::selected(st).into_iter().flat_map(|s| items_of_board(pcb, s)).collect();
                count = items.len();
                if !items.is_empty() {
                    res = sim::memory_store(id, slot, items);
                }
                false
            });
        } else if self.kind_tag() == 1 {
            self.with_sheet(|sheet, st| {
                let sels: Vec<Sel> = if st.multi.is_empty() { vec![st.sel] } else { st.multi.clone() };
                let items: Vec<String> = sels
                    .into_iter()
                    .filter_map(|s| match s {
                        Sel::Part(i) => sheet.parts.get(i).map(|p| p.designator.clone()),
                        _ => None,
                    })
                    .collect();
                count = items.len();
                if !items.is_empty() {
                    res = sim::memory_store(id, slot, items);
                }
                false
            });
        }
        self.status = match res {
            Ok(()) => format!("Stored {count} objects in slot {slot}"),
            Err(e) => e,
        };
    }

    /// Edit > Selection Memory > Recall: selects the objects of `slot` (1 to 8) that still exist.
    pub(super) fn selection_recall(&mut self, slot: usize) {
        let Some(id) = self.active else { return };
        let texts = match sim::memory_recall(id, slot) {
            Ok(t) => t,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let mut found = 0;
        if self.kind_tag() == 2 {
            self.with_pcb(|pcb, st| {
                let mut out: Vec<PcbSel> = vec![];
                for t in &texts {
                    if let Some(s) = sim::parse_board_item(pcb, t).and_then(sel_of_item) {
                        push_unique(&mut out, s);
                    }
                }
                found = out.len();
                st.sel = out.first().copied().unwrap_or(PcbSel::None);
                st.multi = out;
                false
            });
        } else if self.kind_tag() == 1 {
            self.with_sheet(|sheet, st| {
                let out: Vec<Sel> = texts
                    .iter()
                    .filter_map(|t| sheet.parts.iter().position(|p| &p.designator == t).map(Sel::Part))
                    .collect();
                found = out.len();
                st.sel = out.first().copied().unwrap_or(Sel::None);
                st.multi = out;
                false
            });
        }
        self.status = format!("Recalled {found} of {} objects from slot {slot}", texts.len());
    }

    /// Edit > Selection Memory > Clear: `slot` (1 to 8), or every slot when `None`.
    pub(super) fn selection_clear(&mut self, slot: Option<usize>) {
        let Some(id) = self.active else { return };
        self.status = match sim::memory_clear(id, slot) {
            Ok(()) => match slot {
                Some(s) => format!("Cleared slot {s}"),
                None => "Cleared all selection memory slots".into(),
            },
            Err(e) => e,
        };
    }

    /// The slots (1 to 8) of the active document that hold a selection.
    pub(super) fn selection_slots_filled(&self) -> Vec<usize> {
        self.active.map(sim::memory_filled).unwrap_or_default()
    }
}

/// A key press a menu command makes on a library canvas (footprint or symbol). The canvas reads its shortcuts
/// (Ctrl+C, Delete, Home, ...) in its own `keys` function, so the command is posted as that key and the canvas
/// does the work with its own selection and clipboard.
#[derive(Clone, Copy, Debug)]
pub(super) struct MenuKey {
    pub key: egui::Key,
    /// Ctrl (Command on the Mac) held.
    pub command: bool,
}

fn menu_keys_id() -> egui::Id {
    egui::Id::new("lib_canvas_menu_keys")
}

/// The key presses a menu command of the active library document stands for; `None` for other commands.
pub(super) fn library_keys_of(action: &Action) -> Option<Vec<MenuKey>> {
    use egui::Key;
    let k = |key, command| MenuKey { key, command };
    Some(match action {
        Action::Cut => vec![k(Key::X, true)],
        Action::Copy => vec![k(Key::C, true)],
        Action::Paste => vec![k(Key::V, true)],
        Action::Duplicate => vec![k(Key::C, true), k(Key::V, true)],
        Action::Delete => vec![k(Key::Delete, false)],
        Action::SelectAll => vec![k(Key::A, true)],
        Action::Deselect => vec![k(Key::Escape, false)],
        Action::Rotate => vec![k(Key::Space, false)],
        Action::Fit(_) => vec![k(Key::Home, false)],
        _ => return None,
    })
}

/// Queues key presses for the library canvas to read on its next frame (see `inject_menu_keys`).
pub(super) fn post_menu_keys(ctx: &egui::Context, keys: Vec<MenuKey>) {
    ctx.data_mut(|d| d.insert_temp(menu_keys_id(), keys));
}

fn menu_injected_id() -> egui::Id {
    egui::Id::new("lib_canvas_menu_injected")
}

/// True when the last `inject_menu_keys` queued presses for the canvas this frame. A menu click leaves the pointer
/// off the canvas, so the canvas reads these presses even when it is not hovered.
pub(crate) fn menu_keys_injected(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(menu_injected_id()).unwrap_or(false))
}

/// Called by a library canvas before it reads its input: adds the queued presses to the frame's events, so
/// the canvas's own shortcut handling runs them.
/// Copy, Cut and Paste for a canvas, as (copy, cut, paste): the keys Ctrl/Cmd+C, X, V (also what the Edit menu
/// injects), and the clipboard events the window system sends for them instead (Cmd+C on macOS arrives as
/// `Event::Copy`, not as a key). The keys and events are taken, so nothing else acts on them too.
/// Puts `text` (or a short note when it is empty) on the system clipboard after a copy or cut of drawing objects.
/// The objects themselves stay in the app's own clipboard; the system one only needs some text, because the window
/// system (egui-winit) sends Cmd+V / Ctrl+V to the app as a paste event only when the system clipboard holds text:
/// with it empty, or holding an image, the paste key would never reach the canvas.
pub(crate) fn mark_system_clipboard(ctx: &egui::Context, text: Option<String>) {
    let text = text.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "PCBCraft objects".to_string());
    ctx.copy_text(text);
}

pub(crate) fn take_clip_keys(ui: &egui::Ui) -> (bool, bool, bool) {
    use egui::{Event, Key, Modifiers};
    ui.input_mut(|i| {
        let mut copy = i.consume_key(Modifiers::COMMAND, Key::C);
        let mut cut = i.consume_key(Modifiers::COMMAND, Key::X);
        let mut paste = i.consume_key(Modifiers::COMMAND, Key::V);
        i.events.retain(|e| match e {
            Event::Copy => {
                copy = true;
                false
            }
            Event::Cut => {
                cut = true;
                false
            }
            Event::Paste(_) => {
                paste = true;
                false
            }
            _ => true,
        });
        (copy, cut, paste)
    })
}

pub(crate) fn inject_menu_keys(ctx: &egui::Context) {
    let keys: Vec<MenuKey> = ctx.data_mut(|d| d.remove_temp(menu_keys_id())).unwrap_or_default();
    ctx.data_mut(|d| d.insert_temp(menu_injected_id(), !keys.is_empty()));
    if keys.is_empty() {
        return;
    }
    ctx.input_mut(|i| {
        for k in keys {
            let modifiers = if k.command { egui::Modifiers::COMMAND } else { egui::Modifiers::NONE };
            i.events.push(egui::Event::Key {
                key: k.key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
        }
    });
}

/// A View command of a library canvas that is not a key: zoom by a factor about the canvas centre, or the footprint's
/// 2D / 3D view. Posted by the View menu, applied by the canvas on its next frame.
#[derive(Clone, Copy, Debug)]
pub(super) enum CanvasCmd {
    Zoom(f32),
    View3d(bool),
}

fn canvas_cmds_id() -> egui::Id {
    egui::Id::new("lib_canvas_cmds")
}

/// The canvas command a View menu action stands for in a library document; `None` for other actions.
pub(super) fn library_canvas_cmd_of(action: &Action) -> Option<CanvasCmd> {
    Some(match action {
        Action::Zoom(f) => CanvasCmd::Zoom(*f),
        Action::View3d(on) => CanvasCmd::View3d(*on),
        _ => return None,
    })
}

/// Queues a canvas command for the library canvas (see `take_canvas_cmds`).
pub(super) fn post_canvas_cmd(ctx: &egui::Context, cmd: CanvasCmd) {
    ctx.data_mut(|d| {
        let mut cmds: Vec<CanvasCmd> = d.get_temp(canvas_cmds_id()).unwrap_or_default();
        cmds.push(cmd);
        d.insert_temp(canvas_cmds_id(), cmds);
    });
}

/// The commands queued for the library canvas, taken: a canvas calls this once a frame, after its layout.
pub(crate) fn take_canvas_cmds(ctx: &egui::Context) -> Vec<CanvasCmd> {
    ctx.data_mut(|d| d.remove_temp(canvas_cmds_id())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Footprint, FootprintDef, Layer, NetId, PadDef, PadLayers, Track};

    fn pad(number: &str) -> PadDef {
        PadDef {
            number: number.into(),
            pos: [Nm(0), Nm(0)],
            size: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            layers: PadLayers::Top,
            ..Default::default()
        }
    }

    fn fp(designator: &str, x: f64, comment: &str) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "R0603".into(),
            designator: designator.into(),
            comment: comment.into(),
            pos: [Nm::from_mm(x), Nm::from_mm(0.0)],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    /// Two resistors "R1" (x 0) and "R2" (x 5), both "R0603" with value "10k"; one horizontal GND track from
    /// (0, 0) to (10, 0), and a second one on the Bottom layer that no criteria match.
    fn small_board() -> Pcb {
        let mut p = Pcb::default();
        let def = FootprintDef {
            name: "R0603".into(),
            pads: vec![pad("1"), pad("2")],
            ..Default::default()
        };
        p.fp_defs.insert("R0603".into(), def);
        p.footprints.push(fp("R1", 0.0, "10k"));
        p.footprints.push(fp("R2", 5.0, "10k"));
        let track = |layer, y: f64| Track {
            locked: false,
            layer,
            width: Nm::from_mm(0.2),
            points: vec![[Nm::from_mm(0.0), Nm::from_mm(y)], [Nm::from_mm(10.0), Nm::from_mm(y)]],
            net: NetId(0),
        };
        p.tracks.push(track(Layer::Top, 0.0));
        p.tracks.push(track(Layer::Bottom, 4.0));
        p
    }

    /// A headless app with one PCB document holding `small_board`, made the active document.
    fn app_with_board() -> (WorkbenchApp, u64) {
        let mut app = WorkbenchApp::new_headless_demo();
        let id = app.add_doc(0, NewKind::Pcb);
        match find_doc_mut(&mut app.ws, id) {
            Some(Document { kind: DocKind::Pcb(p), .. }) => {
                let b: &mut Pcb = p;
                *b = small_board();
            }
            _ => panic!("no PCB document"),
        }
        app.active = Some(id);
        (app, id)
    }

    fn pcb_of(app: &WorkbenchApp, id: u64) -> &Pcb {
        match find_doc(&app.ws, id).map(|d| &d.kind) {
            Some(DocKind::Pcb(p)) => p,
            _ => panic!("no PCB document"),
        }
    }

    #[test]
    fn align_moves_the_second_footprint_to_the_first_one_and_is_one_undo_step() {
        let (mut app, id) = app_with_board();
        app.state(id).pcb.multi = vec![PcbSel::Fp(0), PcbSel::Fp(1)];
        app.state(id).pcb.sel = PcbSel::Fp(1);
        app.align_selected(AlignOp::Left);
        let pcb = pcb_of(&app, id);
        assert!((pcb.footprints[1].pos[0].mm64() - 0.0).abs() < 1e-6, "R2 moved to the left edge of R1");
        assert_eq!(app.state(id).pcb.undo.len(), 1, "one undo step");
    }

    #[test]
    fn align_needs_two_footprints() {
        let (mut app, id) = app_with_board();
        app.state(id).pcb.multi = vec![PcbSel::Fp(0)];
        app.state(id).pcb.sel = PcbSel::Fp(0);
        app.align_selected(AlignOp::Top);
        assert_eq!(app.status, "Select two or more components to align");
        assert!(app.state(id).pcb.undo.is_empty());
    }

    #[test]
    fn slice_cuts_the_track_the_line_crosses_and_nothing_else() {
        let (mut app, id) = app_with_board();
        let cut = app.slice_tracks_at([5.0, -1.0, 5.0, 1.0]).unwrap();
        assert_eq!(cut, 1, "only the Top track at y 0 is crossed");
        assert_eq!(app.state(id).pcb.undo.len(), 1, "one undo step");
        let none = app.slice_tracks_at([50.0, -1.0, 50.0, 1.0]).unwrap();
        assert_eq!(none, 0, "a line that crosses nothing cuts nothing and adds no undo step");
        assert_eq!(app.state(id).pcb.undo.len(), 1);
    }

    #[test]
    fn selection_memory_stores_recalls_and_clears_a_slot() {
        let (mut app, id) = app_with_board();
        app.state(id).pcb.multi = vec![PcbSel::Fp(0), PcbSel::Fp(1)];
        app.state(id).pcb.sel = PcbSel::Fp(0);
        app.selection_store(7);
        assert!(app.selection_slots_filled().contains(&7));
        // Clear the selection, then recall the slot: both footprints come back.
        app.state(id).pcb.multi.clear();
        app.state(id).pcb.sel = PcbSel::None;
        app.selection_recall(7);
        let st = &app.state(id).pcb;
        assert_eq!(st.multi, vec![PcbSel::Fp(0), PcbSel::Fp(1)]);
        app.selection_clear(Some(7));
        assert!(!app.selection_slots_filled().contains(&7));
    }

    #[test]
    fn shift_f_runs_find_similar_on_a_board() {
        let (app, _id) = app_with_board();
        assert!(matches!(app.cmd_action("edit.find_similar"), Some(Action::FindSimilarDialog)));
    }

    #[test]
    fn a_library_menu_command_is_a_key_or_a_canvas_command_and_not_both() {
        assert!(library_keys_of(&Action::Copy).is_some());
        assert!(library_keys_of(&Action::Zoom(1.25)).is_none());
        assert_eq!(
            library_keys_of(&Action::SelectAll).map(|k| k.len()),
            Some(1),
            "Select All is Ctrl+A on the canvas"
        );
        assert!(library_canvas_cmd_of(&Action::Zoom(1.25)).is_some());
        assert!(library_canvas_cmd_of(&Action::Copy).is_none());
    }
}
