//! Properties of mechanical holes (spec 02 §4): one hole, or several at once. Values that differ between
//! the selected holes show "—"; an edit sets that field on all of them. Sections: Location, Definition,
//! Fabrication, and a 180 x 120 preview of the first hole.

use super::origin;
use super::props_track::{find_bar, len_field, net_combo, net_options, shared, wanted};
use super::{PcbSel, PcbState};
use crate::model::*;
use crate::ui_kit::mixed::{xy_row, MixedCheck, MixedChoice, MixedF32};
use crate::ui_kit::section_mem;
use crate::ui_kit::{self, pal};
use crate::units::Nm;
use eframe::egui::{vec2, Align2, FontId, Ui};

/// One field of the Hole panel, applied to every selected hole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HoleSet {
    /// Absolute centre X and Y (board nanometres).
    X(Nm),
    Y(Nm),
    Locked(bool),
    /// Slot (true) or round (false). A new slot is twice as long as the hole is wide, turned 0.
    Slot(bool),
    Dia(Nm),
    /// Overall slot length, never shorter than the width.
    SlotLen(Nm),
    SlotRot(f32),
    /// Plus and minus tolerance of the finished size.
    TolPlus(Nm),
    TolMinus(Nm),
    /// Plated (PTH) or not (NPTH). Turning plating off clears the net.
    Plated(bool),
    /// Net of a plated hole.
    Net(NetId),
    /// Drilled after assembly (its own drill file).
    AfterAssembly(bool),
    Keepout(Nm),
}

/// Indexes of the selected holes, when every selected object is an existing hole.
pub fn hole_indices(pcb: &Pcb, sels: &[PcbSel]) -> Option<Vec<usize>> {
    let v: Vec<usize> = sels
        .iter()
        .map(|s| match s {
            PcbSel::Hole(i) if *i < pcb.holes.len() => Some(*i),
            _ => None,
        })
        .collect::<Option<Vec<usize>>>()?;
    (!v.is_empty()).then_some(v)
}

/// Applies one field to the holes `idx`. Returns true when a value changed; indexes that do not exist
/// are skipped.
pub fn set_holes(holes: &mut [BoardHole], idx: &[usize], set: HoleSet) -> bool {
    let mut changed = false;
    for &i in idx {
        let Some(h) = holes.get_mut(i) else { continue };
        let before = h.clone();
        match set {
            HoleSet::X(x) => h.pos[0] = x,
            HoleSet::Y(y) => h.pos[1] = y,
            HoleSet::Locked(on) => h.locked = on,
            HoleSet::Slot(true) => {
                if h.shape.is_round() {
                    h.shape = HoleShape::Slot {
                        length: Nm(h.diameter.0 * 2),
                        rot_deg: 0.0,
                    };
                }
            }
            HoleSet::Slot(false) => h.shape = HoleShape::Round,
            HoleSet::Dia(d) => h.diameter = d,
            HoleSet::SlotLen(l) => {
                let w = h.diameter;
                if let HoleShape::Slot { length, .. } = &mut h.shape {
                    *length = l.max(w);
                }
            }
            HoleSet::SlotRot(r) => {
                if let HoleShape::Slot { rot_deg, .. } = &mut h.shape {
                    *rot_deg = r;
                }
            }
            HoleSet::TolPlus(t) => h.fab.tol[0] = t.max(Nm::ZERO),
            HoleSet::TolMinus(t) => h.fab.tol[1] = t.max(Nm::ZERO),
            HoleSet::Plated(on) => {
                h.fab.plated = on;
                if !on {
                    h.net = NetId::NONE;
                }
            }
            HoleSet::Net(n) => {
                if h.fab.plated {
                    h.net = n;
                }
            }
            HoleSet::AfterAssembly(on) => h.fab.after_assembly = on,
            HoleSet::Keepout(k) => h.fab.keepout = k.max(Nm::ZERO),
        }
        if *h != before {
            changed = true;
        }
    }
    changed
}

/// A length in the panel's unit (mm, or mil) as a number.
fn shown_len(nm: Nm, mm: bool) -> f32 {
    if mm {
        nm.mm()
    } else {
        nm.mm() / 0.0254
    }
}

/// A number typed in the panel's unit, as a length.
fn typed_len(v: f32, mm: bool) -> Nm {
    Nm::from_mm_f32(if mm { v } else { v * 0.0254 })
}

/// The Properties panel for `idx` (indexes of holes, all valid). Returns true when the board changed.
pub fn form(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, idx: &[usize], mm: bool) -> bool {
    let q = find_bar(ui);
    let holes: Vec<BoardHole> = idx.iter().map(|&i| pcb.holes[i].clone()).collect();
    let disp = origin::display_origin(pcb);
    let suffix = if mm { " mm" } else { " mil" };
    let dec = if mm { 3 } else { 2 };
    let mut sets: Vec<HoleSet> = vec![];

    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text("Hole"));
        ui.with_layout(eframe::egui::Layout::right_to_left(eframe::egui::Align::Center), |ui| {
            ui.weak(format!("{} selected", idx.len()));
        });
    });
    ui.separator();

    if section_mem(ui, "Hole › Location", "Location") {
        // Shown from the display origin, y up, as the other board forms show X/Y.
        let xs = shared(holes.iter().map(|h| shown_len(h.pos[0] - disp[0], mm)));
        let ys = shared(holes.iter().map(|h| shown_len(disp[1] - h.pos[1], mm)));
        if wanted(&q, "Location") {
            let (x, y) = xy_row(ui, "hole_xy", "Location", xs, ys, suffix, dec);
            if let Some(v) = x {
                sets.push(HoleSet::X(disp[0] + typed_len(v, mm)));
            }
            if let Some(v) = y {
                sets.push(HoleSet::Y(disp[1] - typed_len(v, mm)));
            }
        }
        if wanted(&q, ui_kit::LOCK_LABEL) {
            if let Some(on) = ui_kit::lock_row_mixed(ui, shared(holes.iter().map(|h| h.locked))) {
                sets.push(HoleSet::Locked(on));
            }
        }
    }

    if section_mem(ui, "Hole › Definition", "Definition") {
        if wanted(&q, "Shape") {
            let opts = [(false, "Round".to_string()), (true, "Slot".to_string())];
            ui_kit::prop_row(ui, "Shape", |ui| {
                if let Some(slot) = MixedChoice::new("hole_shape", shared(holes.iter().map(|h| !h.shape.is_round())), &opts).show(ui) {
                    sets.push(HoleSet::Slot(slot));
                }
            });
        }
        if wanted(&q, "Diameter") {
            ui_kit::prop_row(ui, "Diameter", |ui| {
                if let Some(d) = len_field(ui, "hole_dia", shared(holes.iter().map(|h| h.diameter)), mm, true, ui.available_width()) {
                    sets.push(HoleSet::Dia(d));
                }
            });
        }
        // The slot rows only when a selected hole is a slot.
        if holes.iter().any(|h| !h.shape.is_round()) {
            let len = shared(holes.iter().filter_map(|h| match h.shape {
                HoleShape::Slot { length, .. } => Some(length),
                _ => None,
            }));
            let rot = shared(holes.iter().filter_map(|h| match h.shape {
                HoleShape::Slot { rot_deg, .. } => Some(rot_deg),
                _ => None,
            }));
            if wanted(&q, "Slot length") {
                ui_kit::prop_row(ui, "Slot length", |ui| {
                    if let Some(l) = len_field(ui, "hole_slot_len", len, mm, true, ui.available_width()) {
                        sets.push(HoleSet::SlotLen(l));
                    }
                });
            }
            if wanted(&q, "Slot rotation") {
                ui_kit::prop_row(ui, "Slot rotation", |ui| {
                    if let Some(r) = MixedF32::new("hole_slot_rot", rot).suffix("\u{b0}").decimals(1).show(ui) {
                        sets.push(HoleSet::SlotRot(r));
                    }
                });
            }
        }
        if wanted(&q, "Tolerance") {
            let tp = shared(holes.iter().map(|h| shown_len(h.fab.tol[0], mm)));
            let tm = shared(holes.iter().map(|h| shown_len(h.fab.tol[1], mm)));
            ui_kit::prop_row(ui, "Tolerance", |ui| {
                ui.label("+");
                if let Some(v) = MixedF32::new("hole_tol_p", tp).suffix(suffix).decimals(dec).width(76.0).show(ui) {
                    sets.push(HoleSet::TolPlus(typed_len(v, mm)));
                }
                ui.add_space(8.0);
                ui.label("\u{2212}");
                if let Some(v) = MixedF32::new("hole_tol_m", tm).suffix(suffix).decimals(dec).width(76.0).show(ui) {
                    sets.push(HoleSet::TolMinus(typed_len(v, mm)));
                }
            });
        }
        if wanted(&q, "Plated") {
            ui_kit::prop_row(ui, "Plated", |ui| {
                if let Some(on) = MixedCheck::new("hole_plated", shared(holes.iter().map(|h| h.fab.plated))).show(ui) {
                    sets.push(HoleSet::Plated(on));
                }
            });
        }
        // The net only for plated holes.
        if holes.iter().any(|h| h.fab.plated) && wanted(&q, "Net") {
            let opts = net_options(pcb);
            ui_kit::prop_row(ui, "Net", |ui| {
                if let Some(n) = net_combo(ui, "hole_net", shared(holes.iter().map(|h| h.net)), &opts) {
                    sets.push(HoleSet::Net(n));
                }
            });
        }
    }

    if section_mem(ui, "Hole › Fabrication", "Fabrication") {
        if wanted(&q, "When") {
            let opts = [(false, "Drilled with the board".to_string()), (true, "Drilled after assembly".to_string())];
            ui_kit::prop_row(ui, "When", |ui| {
                if let Some(after) = MixedChoice::new("hole_when", shared(holes.iter().map(|h| h.fab.after_assembly)), &opts).show(ui) {
                    sets.push(HoleSet::AfterAssembly(after));
                }
            });
        }
        if wanted(&q, "Keep-out") {
            ui_kit::prop_row(ui, "Keep-out ring", |ui| {
                if let Some(k) = len_field(ui, "hole_keepout", shared(holes.iter().map(|h| h.fab.keepout)), mm, true, ui.available_width()) {
                    sets.push(HoleSet::Keepout(k));
                }
            });
        }
    }

    if section_mem(ui, "Hole › Preview", "Preview") {
        if let Some(h) = holes.first() {
            preview(ui, pcb, st, h, mm);
        }
    }

    let mut changed = false;
    for s in sets {
        changed |= set_holes(&mut pcb.holes, idx, s);
        if let (HoleSet::Dia(d), [_]) = (s, idx) {
            st.hole_dia = d.mm();
        }
    }
    changed
}

/// The hole thumbnail: a 3/4 perspective view of the hole through a semi-transparent piece of the board
/// (`thumb3d::hole`), centred, with the diameter written.
fn preview(ui: &mut Ui, pcb: &Pcb, st: &PcbState, h: &BoardHole, mm: bool) {
    let rect = ui_kit::centered_rect(ui, vec2(ui_kit::form_width(), 140.0));
    let p = ui.painter_at(rect);
    super::thumb3d::hole(&p, rect, pcb, h, &|l| st.color(l));
    let text = if mm {
        format!("\u{d8} {:.3} mm", h.diameter.mm())
    } else {
        format!("\u{d8} {:.2} mil", h.diameter.mm() / 0.0254)
    };
    p.text(
        rect.left_bottom() + vec2(6.0, -4.0),
        Align2::LEFT_BOTTOM,
        text,
        FontId::proportional(12.0),
        pal::WEAK,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hole(x: f32, dia: f32) -> BoardHole {
        BoardHole {
            shape: HoleShape::Round,
            fab: HoleFab::default(),
            net: NetId::NONE,
            locked: false,
            pos: [Nm::from_mm_f32(x), Nm::from_mm_f32(5.0)],
            diameter: Nm::from_mm_f32(dia),
        }
    }

    #[test]
    fn indexes_only_for_holes() {
        let mut pcb = Pcb::default();
        pcb.holes.push(hole(1.0, 3.2));
        assert_eq!(hole_indices(&pcb, &[PcbSel::Hole(0)]), Some(vec![0]));
        assert_eq!(hole_indices(&pcb, &[PcbSel::Hole(0), PcbSel::Hole(3)]), None);
        assert_eq!(hole_indices(&pcb, &[PcbSel::Hole(0), PcbSel::Via(0)]), None);
        assert_eq!(hole_indices(&pcb, &[]), None);
    }

    #[test]
    fn slot_turns_on_twice_the_width_and_back_to_round() {
        let mut hs = vec![hole(1.0, 2.0)];
        assert!(set_holes(&mut hs, &[0], HoleSet::Slot(true)));
        assert_eq!(
            hs[0].shape,
            HoleShape::Slot {
                length: Nm::from_mm(4.0),
                rot_deg: 0.0
            }
        );
        assert!(set_holes(&mut hs, &[0], HoleSet::SlotRot(30.0)));
        // Length never below the width.
        set_holes(&mut hs, &[0], HoleSet::SlotLen(Nm::from_mm(1.0)));
        assert_eq!(
            hs[0].shape,
            HoleShape::Slot {
                length: Nm::from_mm(2.0),
                rot_deg: 30.0
            }
        );
        assert!(set_holes(&mut hs, &[0], HoleSet::Slot(false)));
        assert!(hs[0].shape.is_round());
    }

    #[test]
    fn slot_fields_do_not_touch_round_holes() {
        let mut hs = vec![hole(1.0, 2.0)];
        assert!(!set_holes(&mut hs, &[0], HoleSet::SlotLen(Nm::from_mm(5.0))));
        assert!(!set_holes(&mut hs, &[0], HoleSet::SlotRot(10.0)));
        assert!(hs[0].shape.is_round());
    }

    #[test]
    fn net_only_sticks_to_plated_holes_and_unplating_clears_it() {
        let mut hs = vec![hole(1.0, 2.0)];
        assert!(!set_holes(&mut hs, &[0], HoleSet::Net(NetId(4))), "not plated: no net");
        assert!(set_holes(&mut hs, &[0], HoleSet::Plated(true)));
        assert!(set_holes(&mut hs, &[0], HoleSet::Net(NetId(4))));
        assert_eq!(hs[0].net, NetId(4));
        assert!(set_holes(&mut hs, &[0], HoleSet::Plated(false)));
        assert_eq!(hs[0].net, NetId::NONE);
    }

    #[test]
    fn several_holes_get_the_same_value_and_missing_indexes_are_skipped() {
        let mut hs = vec![hole(1.0, 2.0), hole(3.0, 4.0)];
        assert!(set_holes(&mut hs, &[0, 1, 9], HoleSet::Keepout(Nm::from_mm(0.5))));
        assert!(hs.iter().all(|h| h.fab.keepout == Nm::from_mm(0.5)));
        assert!(!set_holes(&mut hs, &[0, 1], HoleSet::Keepout(Nm::from_mm(0.5))), "no change, no undo step");
        assert!(set_holes(&mut hs, &[1], HoleSet::AfterAssembly(true)));
        assert!(!hs[0].fab.after_assembly && hs[1].fab.after_assembly);
    }

    #[test]
    fn tolerance_is_never_negative() {
        let mut hs = vec![hole(1.0, 2.0)];
        set_holes(&mut hs, &[0], HoleSet::TolMinus(Nm::from_mm(-0.1)));
        assert_eq!(hs[0].fab.tol[1], Nm::ZERO);
        set_holes(&mut hs, &[0], HoleSet::TolPlus(Nm::from_mm(0.05)));
        assert_eq!(hs[0].fab.tol, [Nm::from_mm(0.05), Nm::ZERO]);
    }
}
