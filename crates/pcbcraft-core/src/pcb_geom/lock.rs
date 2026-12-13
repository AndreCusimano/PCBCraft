//! Lock state of the board's objects: which objects a canvas edit leaves alone (pure, no editor state).

use super::PcbSel;
use crate::model::Pcb;

/// The value of `lock_flag_mut` (read only).
pub fn lock_flag(pcb: &Pcb, s: PcbSel) -> Option<bool> {
    match s {
        PcbSel::Fp(i) => pcb.footprints.get(i).map(|x| x.locked),
        PcbSel::Track(i) | PcbSel::TrackSeg(i, _) => pcb.tracks.get(i).map(|x| x.locked),
        PcbSel::Via(i) => pcb.vias.get(i).map(|x| x.locked),
        PcbSel::Hole(i) => pcb.holes.get(i).map(|x| x.locked),
        PcbSel::Fill(i) => pcb.fills.get(i).map(|x| x.locked),
        PcbSel::Arc(i) => pcb.arcs.get(i).map(|x| x.locked),
        PcbSel::Region(i) => pcb.regions.get(i).map(|x| x.locked),
        PcbSel::Line(i) => pcb.lines.get(i).map(|x| x.locked),
        PcbSel::KeepOut(i) => pcb.keepouts.get(i).map(|x| x.locked),
        PcbSel::Dimension(i) => pcb.dimensions.get(i).map(|x| x.locked),
        PcbSel::Room(i) => pcb.rooms.get(i).map(|x| x.locked),
        PcbSel::Text(i) => pcb.texts.get(i).map(|x| x.locked),
        PcbSel::Pour(i) => pcb.pours.get(i).map(|x| x.locked),
        PcbSel::PourCutout(i) => pcb.pour_cutouts.get(i).map(|x| x.locked),
        PcbSel::Note(i) => pcb.notes.get(i).map(|x| x.locked),
        PcbSel::Graphic(i) => pcb.graphics.get(i).map(|x| x.locked),
        PcbSel::StitchArea(i) => pcb.stitch_areas.get(i).map(|x| x.locked),
        PcbSel::Pad(..) | PcbSel::FpDesignator(_) | PcbSel::None => None,
    }
}

/// Whether `s` is locked against canvas and Properties edits (the flag itself can still be changed): its own flag
/// (see `lock_flag`), or for a pad or a designator the flag of its component.
pub fn is_locked(pcb: &Pcb, s: PcbSel) -> bool {
    match s {
        PcbSel::FpDesignator(i) | PcbSel::Pad(i, _) => pcb.footprints.get(i).is_some_and(|f| f.locked),
        _ => lock_flag(pcb, s).unwrap_or(false),
    }
}

/// How many of `sels` are locked (see `is_locked`): the count a Messages line reports when edits stay out.
pub fn locked_count(pcb: &Pcb, sels: &[PcbSel]) -> usize {
    sels.iter().filter(|s| is_locked(pcb, **s)).count()
}

/// The status line for a refused move of locked components: "R1 is locked", "R1, R2 are locked"; None when none is.
pub fn locked_notice(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(format!("{one} is locked")),
        many => Some(format!("{} are locked", many.join(", "))),
    }
}
