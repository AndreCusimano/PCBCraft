//! Library operations: build a library from documents and update documents from a
//! library. Pure functions on the model; the library editor UI comes later.

use crate::library::{builtin_default_footprint, LibComponent, Library};
use crate::model::{DocKind, FootprintDef, Part, PartType, Pcb, Project, ProjectLibrary, Sheet, SymbolDef};
use std::collections::BTreeMap;

/// Make Schematic Library: every symbol definition used in the project's sheets (unique by name).
pub fn symbols_of_project(project: &Project) -> Vec<SymbolDef> {
    let mut out: BTreeMap<String, SymbolDef> = BTreeMap::new();
    for doc in &project.docs {
        if let DocKind::Sheet(s) = &doc.kind {
            for def in s.symbols.values() {
                out.entry(def.name.clone()).or_insert_with(|| def.clone());
            }
        }
    }
    out.into_values().collect()
}

/// Make PCB Library: every footprint definition used in the project's boards (unique by name).
pub fn footprints_of_project(project: &Project) -> Vec<FootprintDef> {
    let mut out: BTreeMap<String, FootprintDef> = BTreeMap::new();
    for doc in &project.docs {
        if let DocKind::Pcb(p) = &doc.kind {
            for def in p.fp_defs.values() {
                out.entry(def.name.clone()).or_insert_with(|| def.clone());
            }
        }
    }
    out.into_values().collect()
}

/// Make Integrated Library: components from the placed parts (symbol + linked footprint + params),
/// unique by component name (or "<symbol>_<value>" when a part has none).
pub fn components_of_project(project: &Project) -> Vec<LibComponent> {
    let pcbs: Vec<&Pcb> = project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::Pcb(p) => Some(&**p),
            _ => None,
        })
        .collect();
    let mut out: Vec<LibComponent> = vec![];
    for doc in &project.docs {
        let DocKind::Sheet(sheet) = &doc.kind else { continue };
        for part in &sheet.parts {
            // Power objects aren't library parts.
            if sheet.is_power(part) {
                continue;
            }
            let name = if part.component.trim().is_empty() {
                format!("{}_{}", part.symbol, part.value)
            } else {
                part.component.clone()
            };
            if out.iter().any(|c| c.name == name) {
                continue;
            }
            let description = if part.description.is_empty() {
                sheet.symbol_of(part).map(|d| d.description.clone()).unwrap_or_default()
            } else {
                part.description.clone()
            };
            let footprint = linked_footprint(&pcbs, part).or_else(|| builtin_default_footprint(&part.symbol).map(str::to_string));
            out.push(LibComponent {
                links: Vec::new(),
                name,
                description,
                symbol: Some(part.symbol.clone()),
                footprints: footprint.into_iter().collect(),
                pin_map: vec![],
                value: part.value.clone(),
                params: part.params.clone(),
                net_tie: false,
                pin_swap: vec![],
                gate_swap: false,
                component_type: String::new(),
                pin_maps: vec![],
                alt_symbols: vec![],
                symbol_alt: 0,
                buy_links: vec![],
            });
        }
    }
    out
}

/// The definition name of the board footprint placed for `part`: the one linked by uid, else the one
/// with the same designator, else one placed from the same library component.
fn linked_footprint(pcbs: &[&Pcb], part: &Part) -> Option<String> {
    let all = || pcbs.iter().flat_map(|p| p.footprints.iter());
    let by_link = (part.uid != 0).then(|| all().find(|f| f.sch_uid == part.uid)).flatten();
    let by_des = || (!part.designator.is_empty()).then(|| all().find(|f| f.designator == part.designator)).flatten();
    let by_comp = || (!part.component.is_empty()).then(|| all().find(|f| f.component == part.component)).flatten();
    by_link.or_else(by_des).or_else(by_comp).map(|f| f.footprint.clone())
}

/// Adds one item to `list`, or replaces the one `same` finds when `replace`. Counts go to
/// `counts` as (added, replaced, skipped).
fn merge_one<T>(list: &mut Vec<T>, item: T, same: impl Fn(&T, &T) -> bool, replace: bool, counts: &mut (usize, usize, usize)) {
    match list.iter().position(|x| same(x, &item)) {
        Some(i) if replace => {
            list[i] = item;
            counts.1 += 1;
        }
        Some(_) => counts.2 += 1,
        None => {
            list.push(item);
            counts.0 += 1;
        }
    }
}

/// Adds definitions/components to the library, replacing ones with the same name when `replace`.
/// Returns (added, replaced, skipped) counts.
pub fn merge_into_library(
    lib: &mut Library,
    symbols: Vec<SymbolDef>,
    footprints: Vec<FootprintDef>,
    comps: Vec<LibComponent>,
    replace: bool,
) -> (usize, usize, usize) {
    let mut counts = (0, 0, 0);
    for s in symbols {
        merge_one(&mut lib.symbols, s, |a, b| a.name == b.name, replace, &mut counts);
    }
    for f in footprints {
        merge_one(&mut lib.footprints, f, |a, b| a.name == b.name, replace, &mut counts);
    }
    for c in comps {
        merge_one(&mut lib.items, c, |a, b| a.name.eq_ignore_ascii_case(b.name.trim()), replace, &mut counts);
    }
    counts
}

/// Update From Libraries: replaces the sheet's embedded symbol definitions with the library's
/// versions (by name). Returns the names updated.
pub fn update_sheet_from_library(sheet: &mut Sheet, lib: &Library) -> Vec<String> {
    update_sheet_from_library_in(sheet, lib, None)
}

/// As `update_sheet_from_library`, the project library `plib` first.
pub fn update_sheet_from_library_in(sheet: &mut Sheet, lib: &Library, plib: Option<&ProjectLibrary>) -> Vec<String> {
    let mut updated = vec![];
    for (name, def) in sheet.symbols.iter_mut() {
        if let Some(new) = crate::project::lookup::symbol_in(plib, Some(lib), name) {
            if new != *def {
                *def = new;
                updated.push(name.clone());
            }
        }
    }
    updated
}

/// Same for a board's footprint definitions.
pub fn update_pcb_from_library(pcb: &mut Pcb, lib: &Library) -> Vec<String> {
    update_pcb_from_library_in(pcb, lib, None)
}

/// As `update_pcb_from_library`, the project library `plib` first.
pub fn update_pcb_from_library_in(pcb: &mut Pcb, lib: &Library, plib: Option<&ProjectLibrary>) -> Vec<String> {
    let mut updated = vec![];
    for (name, def) in pcb.fp_defs.iter_mut() {
        if let Some(new) = crate::project::lookup::footprint_in(plib, Some(lib), name) {
            if new != *def {
                *def = new;
                updated.push(name.clone());
            }
        }
    }
    updated
}

/// Footprint Manager: (designator, footprint name, component, whether the definition exists in
/// the library) for every footprint of the board.
pub fn footprint_report(pcb: &Pcb, lib: &Library) -> Vec<(String, String, String, bool)> {
    pcb.footprints
        .iter()
        .map(|f| {
            (
                f.designator.clone(),
                f.footprint.clone(),
                f.component.clone(),
                lib.footprint(&f.footprint).is_some(),
            )
        })
        .collect()
}

/// Changes the footprint of one placed component (keeps position/rotation/side/nets by pad number).
pub fn change_footprint(pcb: &mut Pcb, designator: &str, new_def: FootprintDef) -> Result<(), String> {
    let i = pcb
        .footprints
        .iter()
        .position(|f| f.designator == designator)
        .ok_or_else(|| format!("No footprint with designator {designator}"))?;
    if new_def.name.trim().is_empty() {
        return Err("The footprint definition needs a name".into());
    }
    let pads: Vec<String> = new_def.pads.iter().map(|p| p.number.clone()).collect();
    let name = new_def.name.clone();
    let f = &mut pcb.footprints[i];
    f.pad_nets.retain(|(pad, _)| pads.contains(pad));
    f.footprint = name.clone();
    pcb.fp_defs.insert(name, new_def);
    Ok(())
}

/// The board component's Footprint combo: the placed footprint `uid` of the PCB document `pcb_doc` takes the
/// definition `def` (`change_footprint`: designator, position, rotation, side and the nets of the pads it keeps).
/// The schematic part linked to it (by `sch_uid`, else by designator) gets the same footprint in `Part::footprint`,
/// so the ECO sees no difference. Returns the id of the sheet document whose part changed, if any.
pub fn switch_footprint(project: &mut Project, pcb_doc: u64, uid: u64, def: FootprintDef) -> Result<Option<u64>, String> {
    let name = def.name.clone();
    let di = project
        .docs
        .iter()
        .position(|d| d.id == pcb_doc && matches!(d.kind, DocKind::Pcb(_)))
        .ok_or("The board is not in the project")?;
    let (sch_uid, des) = match &project.docs[di].kind {
        DocKind::Pcb(b) => b
            .footprints
            .iter()
            .find(|f| f.uid == uid)
            .map(|f| (f.sch_uid, f.designator.clone()))
            .ok_or("No such footprint on the board")?,
        _ => return Err("The board is not in the project".into()),
    };
    if let DocKind::Pcb(b) = &mut project.docs[di].kind {
        change_footprint(b, &des, def)?;
    }
    // The part: by its link (sch_uid) first, then by designator.
    let find = |project: &Project, by_uid: bool| -> Option<(usize, usize)> {
        project.docs.iter().enumerate().find_map(|(k, d)| match &d.kind {
            DocKind::Sheet(s) => s
                .parts
                .iter()
                .position(|p| if by_uid { p.uid == sch_uid } else { p.designator == des })
                .map(|j| (k, j)),
            _ => None,
        })
    };
    let target = (sch_uid != 0).then(|| find(project, true)).flatten().or_else(|| find(project, false));
    let Some((k, j)) = target else { return Ok(None) };
    let id = project.docs[k].id;
    if let DocKind::Sheet(s) = &mut project.docs[k].kind {
        s.parts[j].footprint = name;
    }
    Ok(Some(id))
}

/// The schematic part a placed board footprint is linked to: by `sch_uid` first (any sheet), else by designator.
/// Returns (project doc index, part index).
fn linked_part(project: &Project, sch_uid: u64, des: &str) -> Option<(usize, usize)> {
    let find = |by_uid: bool| {
        project.docs.iter().enumerate().find_map(|(k, d)| match &d.kind {
            DocKind::Sheet(s) => s
                .parts
                .iter()
                .position(|p| if by_uid { p.uid == sch_uid } else { p.designator == des })
                .map(|j| (k, j)),
            _ => None,
        })
    };
    (sch_uid != 0).then(|| find(true)).flatten().or_else(|| find(false))
}

/// The BOM type of the schematic part linked to the placed footprint `uid` of board `pcb_doc` (the board keeps
/// no type of its own: the Type row of its Properties shows and sets the part's). None when nothing is linked.
pub fn footprint_bom_type(project: &Project, pcb_doc: u64, uid: u64) -> Option<PartType> {
    let DocKind::Pcb(b) = &project.docs.iter().find(|d| d.id == pcb_doc)?.kind else {
        return None;
    };
    let f = b.footprints.iter().find(|f| f.uid == uid)?;
    let (k, j) = linked_part(project, f.sch_uid, &f.designator)?;
    match &project.docs[k].kind {
        DocKind::Sheet(s) => Some(s.parts[j].bom_type),
        _ => None,
    }
}

/// The Type row of a board component: the linked schematic part takes BOM type `ty`, so both stay in sync.
/// Returns the id of the sheet document whose part changed (its undo step is the caller's to push, from the
/// `Sheet` it held before), or None when nothing is linked or the type is already `ty`.
pub fn set_footprint_bom_type(project: &mut Project, pcb_doc: u64, uid: u64, ty: PartType) -> Result<Option<u64>, String> {
    let (sch_uid, des) = match &project.docs.iter().find(|d| d.id == pcb_doc).ok_or("The board is not in the project")?.kind {
        DocKind::Pcb(b) => b
            .footprints
            .iter()
            .find(|f| f.uid == uid)
            .map(|f| (f.sch_uid, f.designator.clone()))
            .ok_or("No such footprint on the board")?,
        _ => return Err("The board is not in the project".into()),
    };
    let Some((k, j)) = linked_part(project, sch_uid, &des) else { return Ok(None) };
    let id = project.docs[k].id;
    match &mut project.docs[k].kind {
        DocKind::Sheet(s) if s.parts[j].bom_type != ty => {
            s.parts[j].bom_type = ty;
            Ok(Some(id))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_footprint, builtin_symbol, demo_workspace, Document};
    use std::path::PathBuf;

    fn demo_project() -> Project {
        demo_workspace().projects.into_iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    fn empty_lib() -> Library {
        Library {
            dir: PathBuf::new(),
            items: vec![],
            symbols: vec![],
            footprints: vec![],
            persist: false,
            mem_types: None,
            last_error: None,
        }
    }

    fn pcb_of(p: &Project) -> Pcb {
        p.docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Pcb(b) => Some((**b).clone()),
                _ => None,
            })
            .unwrap()
    }

    fn sheet_of(p: &Project) -> Sheet {
        p.docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Sheet(s) => Some((**s).clone()),
                _ => None,
            })
            .unwrap()
    }

    fn strictly_sorted(names: &[&str]) -> bool {
        names.windows(2).all(|w| w[0] < w[1])
    }

    #[test]
    fn project_symbols_and_footprints_are_unique_and_sorted() {
        let p = demo_project();
        let syms = symbols_of_project(&p);
        let names: Vec<&str> = syms.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names.len(), 7, "{names:?}");
        assert!(strictly_sorted(&names), "{names:?}");
        assert!(names.contains(&"Resistor") && names.contains(&"Integrated Circuit") && names.contains(&"Power Port"));

        // The same sheet twice in the project still gives each symbol once.
        let mut twice = p.clone();
        let copy: Document = twice.docs[0].clone();
        twice.docs.push(Document { id: 99, ..copy });
        assert_eq!(symbols_of_project(&twice).len(), 7);

        let fps = footprints_of_project(&p);
        let names: Vec<&str> = fps.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names.len(), 7, "{names:?}");
        assert!(strictly_sorted(&names), "{names:?}");
        assert!(names.contains(&"DIP-8"));
        let mut twice = p.clone();
        let copy: Document = twice.docs[1].clone();
        twice.docs.push(Document { id: 98, ..copy });
        assert_eq!(footprints_of_project(&twice).len(), 7);
    }

    #[test]
    fn sensor_project_has_no_definitions_or_components() {
        let ws = demo_workspace();
        let sensor = &ws.projects[0];
        assert!(symbols_of_project(sensor).is_empty());
        assert!(footprints_of_project(sensor).is_empty());
        assert!(components_of_project(sensor).is_empty());
    }

    #[test]
    fn components_one_per_part_with_linked_footprints() {
        let comps = components_of_project(&demo_project());
        let mut names: Vec<&str> = comps.iter().map(|c| c.name.as_str()).collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "Capacitor_100n",
                "Capacitor_10u",
                "Diode_LED",
                "Integrated Circuit_TIMER",
                "Resistor_10k",
                "Resistor_470"
            ]
        );
        for c in &comps {
            assert!(c.symbol.is_some(), "{}", c.name);
            assert_eq!(c.footprints.len(), 1, "{} has no footprint", c.name);
            assert!(c.pin_map.is_empty());
        }
        let find = |n: &str| comps.iter().find(|c| c.name == n).unwrap();
        assert_eq!(find("Integrated Circuit_TIMER").footprints, vec!["DIP-8"]);
        assert_eq!(find("Resistor_10k").footprints, vec!["RES-0603"]);
        assert_eq!(find("Capacitor_10u").footprints, vec!["CAP-0603"]);
        assert_eq!(find("Diode_LED").footprints, vec!["LED-0805"]);
        assert_eq!(find("Diode_LED").value, "LED");
    }

    #[test]
    fn components_use_the_part_component_name_when_set() {
        let mut p = demo_project();
        if let DocKind::Sheet(s) = &mut p.docs[0].kind {
            s.parts[1].component = "MY_RES".into();
        }
        let comps = components_of_project(&p);
        assert!(comps.iter().any(|c| c.name == "MY_RES" && c.footprints == vec!["RES-0603"]));
        assert!(!comps.iter().any(|c| c.name == "Resistor_10k"));
    }

    #[test]
    fn merge_counts_added_replaced_and_skipped() {
        let p = demo_project();
        let mut lib = empty_lib();
        let (s, f, c) = (symbols_of_project(&p), footprints_of_project(&p), components_of_project(&p));
        assert_eq!(merge_into_library(&mut lib, s.clone(), f.clone(), c.clone(), false), (20, 0, 0));
        assert_eq!((lib.symbols.len(), lib.footprints.len(), lib.items.len()), (7, 7, 6));

        // Same again without replace: everything is skipped.
        assert_eq!(merge_into_library(&mut lib, s.clone(), f.clone(), c.clone(), false), (0, 0, 20));

        // One new symbol and one changed symbol, replace off: the new one is added, the old one skipped.
        let mut gnd = builtin_symbol("Ground Port").unwrap();
        gnd.name = "MY_GND".into();
        let mut changed = builtin_symbol("Resistor").unwrap();
        changed.description = "edited".into();
        assert_eq!(
            merge_into_library(&mut lib, vec![gnd.clone(), changed.clone()], vec![], vec![], false),
            (1, 0, 1)
        );
        assert_eq!(lib.symbol("Resistor").unwrap().description, builtin_symbol("Resistor").unwrap().description);

        // With replace on, the changed symbol is replaced.
        assert_eq!(merge_into_library(&mut lib, vec![changed.clone()], vec![], vec![], true), (0, 1, 0));
        assert_eq!(lib.symbol("Resistor").unwrap().description, "edited");
        assert_eq!(lib.symbols.len(), 8);
    }

    #[test]
    fn update_sheet_replaces_a_modified_definition() {
        let p = demo_project();
        let mut lib = empty_lib();
        merge_into_library(&mut lib, symbols_of_project(&p), vec![], vec![], false);
        let mut sheet = sheet_of(&p);
        sheet.symbols.get_mut("Resistor").unwrap().description = "hand edit".into();
        assert_eq!(update_sheet_from_library(&mut sheet, &lib), vec!["Resistor"]);
        assert_eq!(sheet.symbols["Resistor"], lib.symbol("Resistor").unwrap());
        assert!(update_sheet_from_library(&mut sheet, &lib).is_empty(), "second run changes nothing");
    }

    #[test]
    fn update_pcb_replaces_a_modified_definition() {
        let p = demo_project();
        let mut lib = empty_lib();
        merge_into_library(&mut lib, vec![], footprints_of_project(&p), vec![], false);
        let mut pcb = pcb_of(&p);
        pcb.fp_defs.get_mut("RES-0603").unwrap().description = "hand edit".into();
        assert_eq!(update_pcb_from_library(&mut pcb, &lib), vec!["RES-0603"]);
        assert_eq!(pcb.fp_defs["RES-0603"], lib.footprint("RES-0603").unwrap());
        assert!(update_pcb_from_library(&mut pcb, &lib).is_empty());
    }

    #[test]
    fn switching_the_footprint_keeps_the_placement_and_the_eco_sees_no_difference() {
        use crate::netlist::eco::{diff, EcoChange};
        let mut p = demo_project();
        let pcb_doc = p.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).unwrap().id;
        // The board's R2 gets a uid (the Footprint combo works by uid).
        if let Some(d) = p.docs.iter_mut().find(|d| d.id == pcb_doc) {
            if let DocKind::Pcb(b) = &mut d.kind {
                b.footprints.iter_mut().find(|f| f.designator == "R2").unwrap().uid = 7777;
            }
        }
        let before = pcb_of(&p).footprints.iter().find(|f| f.designator == "R2").unwrap().clone();
        assert!(!before.pad_nets.is_empty());

        // R2 takes CAP-0603 (the same pad numbers): the board and the linked schematic part both change.
        let cap = builtin_footprint("CAP-0603").unwrap();
        let sheet_doc = switch_footprint(&mut p, pcb_doc, 7777, cap).unwrap();
        assert!(sheet_doc.is_some(), "the schematic part of R2 changed");
        let pcb = pcb_of(&p);
        let r2 = pcb.footprints.iter().find(|f| f.designator == "R2").unwrap();
        assert_eq!(r2.footprint, "CAP-0603");
        assert_eq!(r2.pad_nets, before.pad_nets, "nets kept by pad number");
        assert_eq!((r2.pos, r2.rot_deg, r2.bottom), (before.pos, before.rot_deg, before.bottom));
        let part_fp = p
            .docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Sheet(s) => s.parts.iter().find(|x| x.designator == "R2").map(|x| x.footprint.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(part_fp, "CAP-0603");

        // The netlist of the project now names CAP-0603 for R2, so the ECO has nothing to change it back.
        let nl = crate::netlist::extract(&p, &empty_lib());
        let changes = diff(&nl, &pcb);
        assert!(
            !changes
                .iter()
                .any(|c| matches!(c, EcoChange::ChangeFootprint { designator, .. } if designator == "R2")),
            "{changes:?}"
        );

        // A footprint of an unknown uid is refused and nothing changes.
        assert!(switch_footprint(&mut p, pcb_doc, 1, builtin_footprint("CAP-0603").unwrap()).is_err());
    }

    #[test]
    fn board_type_change_syncs_to_the_linked_schematic_part() {
        let mut p = demo_project();
        let pcb_doc = p.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).unwrap().id;
        if let Some(d) = p.docs.iter_mut().find(|d| d.id == pcb_doc) {
            if let DocKind::Pcb(b) = &mut d.kind {
                b.footprints.iter_mut().find(|f| f.designator == "R2").unwrap().uid = 8888;
            }
        }
        // The part linked by designator (no sch_uid) gets the type; the board reads it back.
        let sheet_id = set_footprint_bom_type(&mut p, pcb_doc, 8888, PartType::DoNotPlace).unwrap();
        assert!(sheet_id.is_some(), "the schematic part of R2 changed");
        assert_eq!(footprint_bom_type(&p, pcb_doc, 8888), Some(PartType::DoNotPlace));
        let part = p
            .docs
            .iter()
            .find_map(|d| match &d.kind {
                DocKind::Sheet(s) => s.parts.iter().find(|x| x.designator == "R2").map(|x| x.bom_type),
                _ => None,
            })
            .unwrap();
        assert_eq!(part, PartType::DoNotPlace);
        // The same type again is no change; an unknown footprint is refused.
        assert_eq!(set_footprint_bom_type(&mut p, pcb_doc, 8888, PartType::DoNotPlace).unwrap(), None);
        assert!(set_footprint_bom_type(&mut p, pcb_doc, 1, PartType::Standard).is_err());
    }

    #[test]
    fn change_footprint_keeps_nets_of_matching_pads() {
        let p = demo_project();
        let mut pcb = pcb_of(&p);
        let idx = |d: &str| pcb.footprints.iter().position(|f| f.designator == d).unwrap();
        let (r1, r2) = (idx("R1"), idx("R2"));
        let r2_before = pcb.footprints[r2].clone();
        let r1_before = pcb.footprints[r1].clone();
        assert!(!r2_before.pad_nets.is_empty() && !r1_before.pad_nets.is_empty());

        // R2 to a footprint with the same pad numbers: all its nets stay.
        let cap = builtin_footprint("CAP-0603").unwrap();
        change_footprint(&mut pcb, "R2", cap.clone()).unwrap();
        assert_eq!(pcb.footprints[r2].footprint, "CAP-0603");
        assert_eq!(pcb.footprints[r2].pad_nets, r2_before.pad_nets);
        assert_eq!(
            (pcb.footprints[r2].pos, pcb.footprints[r2].rot_deg, pcb.footprints[r2].bottom),
            (r2_before.pos, r2_before.rot_deg, r2_before.bottom)
        );
        assert!(pcb.fp_defs.contains_key("CAP-0603"));

        // R1 to a footprint with only pad 2: R1's net is on pad 1, so it is dropped.
        let mut only2 = builtin_footprint("RES-0603").unwrap();
        only2.name = "ONE-PAD".into();
        only2.pads.retain(|p| p.number == "2");
        change_footprint(&mut pcb, "R1", only2.clone()).unwrap();
        let expected: Vec<_> = r1_before.pad_nets.iter().filter(|(pad, _)| pad == "2").cloned().collect();
        assert_eq!(pcb.footprints[r1].pad_nets, expected);
        assert!(expected.is_empty());
        assert_eq!(pcb.footprints[r1].footprint, "ONE-PAD");
        assert_eq!(pcb.fp_defs["ONE-PAD"].pads.len(), 1);
        assert_eq!(pcb.footprints[r1].pos, r1_before.pos);

        assert!(change_footprint(&mut pcb, "NOPE", cap).is_err());
    }

    #[test]
    fn footprint_report_flags_unknown_definitions() {
        let p = demo_project();
        let mut pcb = pcb_of(&p);
        let lib = empty_lib();
        let rows = footprint_report(&pcb, &lib);
        assert_eq!(rows.len(), 13);
        assert!(rows.iter().all(|r| r.3), "built-in definitions are known: {rows:?}");
        assert_eq!(rows[0].0, "SW1");
        assert_eq!(rows[6], ("R1".into(), "RES-0603".into(), String::new(), true));

        pcb.footprints[0].footprint = "NOPE".into();
        let rows = footprint_report(&pcb, &lib);
        assert_eq!(rows[0], ("SW1".into(), "NOPE".into(), String::new(), false));
        assert_eq!(rows.iter().filter(|r| !r.3).count(), 1);
    }
}
