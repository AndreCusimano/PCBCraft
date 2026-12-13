//! Replace Component for schematic parts: a part takes another library component (its symbol, footprints and
//! parameters), keeping its designator, position, rotation, mirror and wire connections. Wires follow the pins
//! by pin number. Also the library source of a part ("Project library", "PCBCraft" or "Not in library").

use super::geom::pins_world;
use super::props_part::pins_of;
use crate::library::LibComponent;
use crate::model::{Sheet, SymbolDef};

/// Where a placed component comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibSource {
    /// The project's copy of the general library (the project library document).
    Project,
    /// The system library "PCBCraft" (the general library).
    System,
    /// Not placed from any library component.
    None,
}

impl LibSource {
    pub fn label(self) -> &'static str {
        match self {
            LibSource::Project => "Project library",
            LibSource::System => "PCBCraft",
            LibSource::None => "Not in library",
        }
    }
}

/// The source of component `name`: the project library first, then the system library, else none. Names are
/// compared ignoring case. An empty name is never in a library.
pub fn source_of(name: &str, project_names: &[&str], system_names: &[&str]) -> LibSource {
    let name = name.trim();
    if name.is_empty() {
        return LibSource::None;
    }
    let same = |n: &&str| n.eq_ignore_ascii_case(name);
    if project_names.iter().any(same) {
        LibSource::Project
    } else if system_names.iter().any(same) {
        LibSource::System
    } else {
        LibSource::None
    }
}

/// What a replacement did beyond the change itself: pins of the old symbol with no pin of the same number on the
/// new one (their wire ends stay where they were, now loose), and how many wire ends followed their pin.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplaceReport {
    pub lost_pins: Vec<String>,
    pub moved_ends: usize,
}

const EPS: f32 = 0.01;

/// Replaces the component of part `i` of `sheet` with `comp`, whose symbol is `def`. The symbol definition is added
/// to the sheet when the sheet does not have one of that name yet. Returns what was lost (see `ReplaceReport`).
/// Panics if `i` is out of range; callers pass a valid index.
pub fn replace_part(sheet: &mut Sheet, i: usize, comp: &LibComponent, def: &SymbolDef) -> ReplaceReport {
    let old_part = sheet.parts[i].clone();
    // Old pins by number with their tips in sheet coordinates.
    let old_numbers: Vec<String> = pins_of(sheet, &old_part).into_iter().map(|p| p.number).collect();
    let old_tips = pins_world(sheet, &old_part);
    let old: Vec<(String, [f32; 2])> = old_numbers.into_iter().zip(old_tips).map(|(n, t)| (n, [t.x, t.y])).collect();

    if !sheet.symbols.contains_key(&def.name) {
        sheet.symbols.insert(def.name.clone(), def.clone());
    }
    {
        let p = &mut sheet.parts[i];
        p.symbol = def.name.clone();
        p.component = comp.name.clone();
        p.value = comp.value.clone();
        p.params = comp.params.clone();
        p.alt = comp.symbol_alt.min(def.alt_count().saturating_sub(1));
        p.part = if def.alt_def(p.alt).parts_count() > 1 { 1 } else { 0 };
        p.footprint = String::new();
    }
    let new_part = sheet.parts[i].clone();
    let new_numbers: Vec<String> = pins_of(sheet, &new_part).into_iter().map(|p| p.number).collect();
    let new_tips = pins_world(sheet, &new_part);
    let new: Vec<(String, [f32; 2])> = new_numbers.into_iter().zip(new_tips).map(|(n, t)| (n, [t.x, t.y])).collect();

    // Map each old tip with a counterpart on the new symbol to it; the rest are lost.
    let mut report = ReplaceReport::default();
    let mut moves: Vec<([f32; 2], [f32; 2])> = vec![];
    for (num, from) in &old {
        match new.iter().find(|(n, _)| n == num) {
            Some((_, to)) => moves.push((*from, *to)),
            None => {
                if !report.lost_pins.contains(num) {
                    report.lost_pins.push(num.clone());
                }
            }
        }
    }
    for w in sheet.wires.iter_mut() {
        for pt in w.points.iter_mut() {
            if let Some((_, to)) = moves.iter().find(|(from, _)| (from[0] - pt[0]).abs() < EPS && (from[1] - pt[1]).abs() < EPS) {
                if (to[0] - pt[0]).abs() > EPS || (to[1] - pt[1]).abs() > EPS {
                    *pt = *to;
                    report.moved_ends += 1;
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_symbol, Part, Wire};

    fn comp(name: &str, symbol: &str, value: &str) -> LibComponent {
        LibComponent {
            name: name.into(),
            description: String::new(),
            symbol: Some(symbol.into()),
            footprints: vec!["RES-0603".into()],
            pin_map: vec![],
            value: value.into(),
            params: vec![("Tolerance".into(), "5%".into())],
            net_tie: false,
            pin_swap: vec![],
            gate_swap: false,
            component_type: String::new(),
            pin_maps: vec![],
            alt_symbols: vec![],
            symbol_alt: 0,
            buy_links: vec![],
            links: vec![],
        }
    }

    /// A sheet with one resistor R1 (designator kept) and a wire on each of its pin tips.
    fn sheet_with_resistor() -> Sheet {
        let mut sheet = Sheet::default();
        sheet.use_symbol("Resistor");
        sheet.parts.push(Part {
            uid: 7,
            symbol: "Resistor".into(),
            pos: [40.0, 30.0],
            rot: 1,
            designator: "R1".into(),
            value: "1k".into(),
            mirror_x: true,
            ..Default::default()
        });
        let tips = pins_world(&sheet, &sheet.parts[0].clone());
        for t in tips {
            sheet.wires.push(Wire {
                color: None,
                locked: false,
                width: Default::default(),
                points: vec![[t.x, t.y], [t.x + 10.0, t.y]],
                net_no: 0,
            });
        }
        sheet
    }

    #[test]
    fn source_is_project_then_system_then_none() {
        assert_eq!(source_of("RES_10K", &["RES_10K"], &["RES_10K"]), LibSource::Project);
        assert_eq!(source_of("res_10k", &[], &["RES_10K"]), LibSource::System, "case is ignored");
        assert_eq!(source_of("Other", &["RES_10K"], &["RES_10K"]), LibSource::None);
        assert_eq!(source_of("", &[""], &[]), LibSource::None, "a part with no component");
        assert_eq!(LibSource::System.label(), "PCBCraft");
        assert_eq!(LibSource::None.label(), "Not in library");
    }

    #[test]
    fn replace_keeps_designator_position_rotation_mirror_and_wires() {
        let mut sheet = sheet_with_resistor();
        let before_tips = pins_world(&sheet, &sheet.parts[0].clone());
        let def = builtin_symbol("Resistor").unwrap();
        let c = comp("CAP_100N", "Resistor", "100n");
        let rep = replace_part(&mut sheet, 0, &c, &def);
        let p = &sheet.parts[0];
        assert_eq!((p.designator.as_str(), p.pos, p.rot, p.mirror_x), ("R1", [40.0, 30.0], 1, true));
        assert_eq!(p.uid, 7);
        assert_eq!(p.component, "CAP_100N");
        assert_eq!(p.value, "100n");
        assert_eq!(p.params, vec![("Tolerance".to_string(), "5%".to_string())]);
        assert!(rep.lost_pins.is_empty());
        // Same symbol: the pins stay where they were, so every wire end is in place.
        let after_tips = pins_world(&sheet, &sheet.parts[0].clone());
        assert_eq!(before_tips.len(), after_tips.len());
        assert_eq!(rep.moved_ends, 0);
        assert_eq!(sheet.wires[0].points[0], [before_tips[0].x, before_tips[0].y]);
    }

    #[test]
    fn a_pin_missing_on_the_new_symbol_is_reported_and_its_wire_stays() {
        let mut sheet = sheet_with_resistor();
        // A new symbol with pin "1" only, placed where pin 1 was, so pin 2 disappears.
        let mut def = builtin_symbol("Resistor").unwrap();
        let mut only = def.pins[0].clone();
        only.number = "1".into();
        def.pins = vec![only];
        def.name = "One Pin".into();
        let old_pin2 = {
            let tips = pins_world(&sheet, &sheet.parts[0].clone());
            let pins = pins_of(&sheet, &sheet.parts[0].clone());
            let i = pins.iter().position(|p| p.number == "2").expect("pin 2");
            [tips[i].x, tips[i].y]
        };
        let rep = replace_part(&mut sheet, 0, &comp("ONE_PIN", "Resistor", ""), &def);
        assert_eq!(rep.lost_pins, vec!["2".to_string()]);
        assert!(sheet.wires.iter().any(|w| w.points[0] == old_pin2), "the wire on pin 2 stays where it was");
    }

    #[test]
    fn part_colour_overrides_round_trip_through_save() {
        use crate::model::PartColours;
        let mut p = Part {
            symbol: "Resistor".into(),
            designator: "R1".into(),
            ..Default::default()
        };
        // No override: nothing is written, so older saves and untouched parts stay as they were.
        let plain = serde_json::to_string(&p).unwrap();
        assert!(!plain.contains("colours"), "{plain}");
        p.colours = PartColours {
            fill: Some([0x12, 0x34, 0x56]),
            line: None,
            pin: Some([1, 2, 3]),
        };
        let text = serde_json::to_string(&p).unwrap();
        let back: Part = serde_json::from_str(&text).unwrap();
        assert_eq!(back.colours, p.colours);
        assert_eq!(back.colours.line, None, "an unset colour stays the sheet's");
        // A part saved before the field existed loads with no override.
        let old: Part = serde_json::from_str(&plain).unwrap();
        assert!(old.colours.is_none());
    }

    #[test]
    fn a_new_symbol_is_added_to_the_sheet_once() {
        let mut sheet = sheet_with_resistor();
        let mut def = builtin_symbol("Capacitor").unwrap();
        def.name = "Cap Lib".into();
        replace_part(&mut sheet, 0, &comp("C", "Cap Lib", ""), &def);
        assert!(sheet.symbols.contains_key("Cap Lib"));
        assert_eq!(sheet.parts[0].symbol, "Cap Lib");
    }
}
