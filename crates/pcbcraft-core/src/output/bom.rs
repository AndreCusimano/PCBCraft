//! Bill of materials and pick-and-place with variants. Grouping: same value + footprint +
//! component → one line with the designators sorted naturally (R2 before R10).

use crate::library::{builtin_default_footprint, Library};
use crate::model::{DocKind, PartType, Pcb, PnpSide, Project, Variant};
use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct BomLine {
    pub designators: Vec<String>,
    pub quantity: usize,
    pub value: String,
    pub footprint: String,
    pub component: String,
    pub description: String,
    pub params: Vec<(String, String)>,
    pub fitted: bool,
    /// Part Type Do Not Place: listed but not mounted (written in the Note column).
    pub dnp: bool,
}

/// BOM of the project's schematics, with `variant` applied (None = no variation). Not-fitted parts
/// are listed separately with `fitted = false`.
pub fn bom(project: &Project, variant: Option<&Variant>) -> Vec<BomLine> {
    bom_with_lib(project, variant, None)
}

/// As `bom`, with the library: a part placed from a library component gets that component's first
/// footprint and description when the part has none of its own.
pub fn bom_with_lib(project: &Project, variant: Option<&Variant>, lib: Option<&Library>) -> Vec<BomLine> {
    // Board footprints by designator (the first board that has the designator wins).
    let board: Vec<(&str, &str)> = project
        .docs
        .iter()
        .filter_map(|d| if let DocKind::Pcb(p) = &d.kind { Some(p) } else { None })
        .flat_map(|p| p.footprints.iter().map(|f| (f.designator.as_str(), f.footprint.as_str())))
        .collect();
    let plib = crate::project::lookup::project_library(project);
    let mut lines: Vec<BomLine> = vec![];
    for doc in &project.docs {
        let DocKind::Sheet(sheet) = &doc.kind else { continue };
        for part in sheet.parts.iter().filter(|p| !sheet.is_power(p)) {
            // The effective Type in the variant (base Type when `variant` is None or has no override).
            let ptype = variant.map_or(part.bom_type, |v| v.part_type(&part.designator, part.bom_type));
            if ptype == PartType::NotInBom {
                continue;
            }
            let dnp = ptype == PartType::DoNotPlace;
            // A Do Not Place part is listed marked DNP; one that the variant makes DNP is also "not fitted".
            let fitted = !dnp || part.bom_type == PartType::DoNotPlace;
            // The Alternate Part of the variant stands in for the component: its comment (value), library reference,
            // footprint and description are the alternate's.
            let alt = variant.and_then(|v| v.alternate(&part.designator)).map(str::to_string);
            let comp_name = alt.clone().unwrap_or_else(|| part.component.clone());
            // Project library first, then the general library.
            let comp_owned = (!comp_name.is_empty())
                .then(|| crate::project::lookup::component_in(plib, lib, &comp_name))
                .flatten();
            let comp = comp_owned.as_ref();
            let value = variant
                .and_then(|v| v.param(&part.designator, "Value"))
                .map(str::to_string)
                .or_else(|| comp.filter(|_| alt.is_some()).map(|c| c.value.clone()).filter(|v| !v.is_empty()))
                .unwrap_or_else(|| part.value.clone());
            let footprint = comp
                .and_then(|c| c.footprints.first().cloned())
                .or_else(|| board.iter().find(|(d, _)| *d == part.designator).map(|(_, f)| f.to_string()))
                .or_else(|| builtin_default_footprint(&part.symbol).map(str::to_string))
                .unwrap_or_else(|| "-".into());
            let description = [
                part.description.as_str(),
                comp.map_or("", |c| c.description.as_str()),
                sheet.symbol_of(part).map_or("", |s| s.description.as_str()),
            ]
            .into_iter()
            .find(|d| !d.is_empty())
            .unwrap_or("")
            .to_string();
            match lines
                .iter_mut()
                .find(|l| l.fitted == fitted && l.dnp == dnp && l.value == value && l.footprint == footprint && l.component == comp_name)
            {
                Some(line) => {
                    if !line.designators.contains(&part.designator) {
                        line.designators.push(part.designator.clone());
                    }
                }
                None => lines.push(BomLine {
                    designators: vec![part.designator.clone()],
                    quantity: 0,
                    value,
                    footprint,
                    component: comp_name.clone(),
                    description,
                    params: part.params.clone(),
                    fitted,
                    dnp,
                }),
            }
        }
    }
    for line in &mut lines {
        line.designators.sort_by(|a, b| natural_cmp(a, b));
        line.quantity = line.designators.len();
    }
    lines.sort_by(|a, b| b.fitted.cmp(&a.fitted).then_with(|| natural_cmp(&a.designators[0], &b.designators[0])));
    lines
}

/// The columns of the BOM CSV, in the standard order.
pub const BOM_COLUMNS: [&str; 8] = ["Designators", "Quantity", "Value", "Footprint", "Component", "Description", "Fitted", "Note"];

/// BOM as CSV: designators, quantity, value, footprint, component, description, fitted.
pub fn bom_csv(lines: &[BomLine]) -> String {
    bom_csv_columns(lines, &[])
}

/// BOM as CSV with the named columns in the given order (empty = all, in the standard order). A name that
/// is not a BOM column is left out.
pub fn bom_csv_columns(lines: &[BomLine], columns: &[String]) -> String {
    let cols: Vec<&str> = if columns.is_empty() {
        BOM_COLUMNS.to_vec()
    } else {
        columns.iter().map(String::as_str).filter(|c| BOM_COLUMNS.contains(c)).collect()
    };
    let mut s = format!("{}\n", cols.join(","));
    for l in lines {
        let cells: Vec<String> = cols
            .iter()
            .map(|c| match *c {
                "Designators" => csv_field(&l.designators.join(", ")),
                "Quantity" => l.quantity.to_string(),
                "Value" => csv_field(&l.value),
                "Footprint" => csv_field(&l.footprint),
                "Component" => csv_field(&l.component),
                "Description" => csv_field(&l.description),
                "Fitted" => (if l.fitted { "true" } else { "false" }).to_string(),
                _ => (if l.dnp { "DNP" } else { "" }).to_string(),
            })
            .collect();
        s.push_str(&cells.join(","));
        s.push('\n');
    }
    s
}

/// The lines with one part each: every designator of a grouped line becomes a line of quantity 1.
pub fn ungroup(lines: &[BomLine]) -> Vec<BomLine> {
    lines
        .iter()
        .flat_map(|l| {
            l.designators.iter().map(move |d| BomLine {
                designators: vec![d.clone()],
                quantity: 1,
                ..l.clone()
            })
        })
        .collect()
}

/// A CSV field in double quotes, with inner quotes doubled.
fn csv_field(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Pick-and-place CSV of the board with `variant` applied (not-fitted parts left out).
/// Columns: designator, comment, footprint, layer, centre X and Y (mm), rotation. X and Y are
/// measured from the display origin (`origin::display_origin`: the board's bottom-left corner
/// unless the person set the origin), Y up, as pick-and-place machines expect.
pub fn pnp_csv(pcb: &Pcb, variant: Option<&Variant>) -> String {
    pnp_csv_skip(pcb, variant, &[])
}

/// Designators of the schematic parts whose Type is Do Not Place (they are not mounted) with `variant`
/// applied (None = the base Types).
pub fn dnp_designators(project: &Project, variant: Option<&Variant>) -> Vec<String> {
    let mut out = vec![];
    for doc in &project.docs {
        if let DocKind::Sheet(s) = &doc.kind {
            out.extend(
                s.parts
                    .iter()
                    .filter(|p| variant.map_or(p.bom_type, |v| v.part_type(&p.designator, p.bom_type)) == PartType::DoNotPlace)
                    .map(|p| p.designator.clone()),
            );
        }
    }
    out
}

/// The columns of the pick-and-place CSV, in the standard order.
pub const PNP_COLUMNS: [&str; 7] = ["Designator", "Comment", "Footprint", "Layer", "Center-X(mm)", "Center-Y(mm)", "Rotation"];

/// As `pnp_csv`, also leaving out the designators in `skip` (see `dnp_designators`).
pub fn pnp_csv_skip(pcb: &Pcb, variant: Option<&Variant>, skip: &[String]) -> String {
    pnp_csv_with(pcb, variant, skip, &PnpStyle::default())
}

/// What a pick-and-place list holds: the columns (empty = all, standard order), the text between two
/// fields (empty = a comma), the sides, and inches instead of millimetres for the centre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PnpStyle {
    pub columns: Vec<String>,
    pub separator: String,
    pub side: Option<PnpSide>,
    pub inch: bool,
}

/// The pick-and-place CSV of `style` (see `PnpStyle`); `skip` leaves out designators (see `dnp_designators`).
pub fn pnp_csv_with(pcb: &Pcb, variant: Option<&Variant>, skip: &[String], style: &PnpStyle) -> String {
    let cols: Vec<&str> = if style.columns.is_empty() {
        PNP_COLUMNS.to_vec()
    } else {
        style.columns.iter().map(String::as_str).filter(|c| PNP_COLUMNS.contains(c)).collect()
    };
    let sep = if style.separator.is_empty() { "," } else { style.separator.as_str() };
    let side = style.side.unwrap_or(PnpSide::Both);
    let (unit, div) = if style.inch { ("in", 25.4) } else { ("mm", 1.0) };
    let header: Vec<String> = cols.iter().map(|c| c.replace("(mm)", &format!("({unit})"))).collect();
    let mut s = format!("{}\n", header.join(sep));
    let o = crate::pcb_geom::origin::display_origin(pcb);
    for f in pcb
        .footprints
        .iter()
        .filter(|f| !f.footprint.starts_with(crate::model::panel::FEATURE_PREFIX))
        .filter(|f| variant.is_none_or(|v| v.part_type(&f.designator, PartType::Standard) != PartType::DoNotPlace))
        .filter(|f| !skip.contains(&f.designator))
        .filter(|f| match side {
            PnpSide::Both => true,
            PnpSide::Top => !f.bottom,
            PnpSide::Bottom => f.bottom,
        })
    {
        let cells: Vec<String> = cols
            .iter()
            .map(|c| match *c {
                "Designator" => format!("\"{}\"", f.designator),
                "Comment" => format!("\"{}\"", f.comment),
                "Footprint" => format!("\"{}\"", f.footprint),
                "Layer" => (if f.bottom { "BottomLayer" } else { "TopLayer" }).to_string(),
                "Center-X(mm)" if style.inch => format!("{:.4}", (f.pos[0] - o[0]).mm64() / div),
                "Center-Y(mm)" if style.inch => format!("{:.4}", (o[1] - f.pos[1]).mm64() / div),
                "Center-X(mm)" => format!("{:.3}", (f.pos[0] - o[0]).mm64()),
                "Center-Y(mm)" => format!("{:.3}", (o[1] - f.pos[1]).mm64()),
                _ => f.rot_deg.to_string(),
            })
            .collect();
        s.push_str(&cells.join(sep));
        s.push('\n');
    }
    s
}

/// Natural sort order for designators: digit runs compare as numbers ("R2" < "R10"), and
/// "C1" < "C1A" < "C2". Identical strings are equal.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (chunks(a).into_iter(), chunks(b).into_iter());
    loop {
        match (x.next(), y.next()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) => {
                let o = if p.starts_with(|c: char| c.is_ascii_digit()) && q.starts_with(|c: char| c.is_ascii_digit()) {
                    let (pt, qt) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
                    // Same number: the shorter spelling (fewer leading zeros) first.
                    pt.len().cmp(&qt.len()).then_with(|| pt.cmp(qt)).then_with(|| p.len().cmp(&q.len()))
                } else {
                    p.cmp(q)
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

/// Splits a string into runs of digits and runs of other characters.
fn chunks(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let mut prev: Option<bool> = None;
    for (i, c) in s.char_indices() {
        let d = c.is_ascii_digit();
        if prev.is_some_and(|p| p != d) {
            out.push(&s[start..i]);
            start = i;
        }
        prev = Some(d);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, Document, Footprint, Part, Sheet};
    use crate::units::Nm;

    fn part(designator: &str, symbol: &str, value: &str) -> Part {
        Part {
            uid: 0,
            symbol: symbol.into(),
            pos: [0.0, 0.0],
            rot: 0,
            designator: designator.into(),
            value: value.into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        }
    }

    fn project_with(parts: Vec<Part>) -> Project {
        let mut sheet = Sheet { parts, ..Sheet::default() };
        sheet.ensure_defs();
        let mut p = Project::new("Test.PrjPcb".into());
        p.docs.push(Document {
            id: 1,
            name: "Test.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(sheet)),
        });
        p
    }

    fn fp(designator: &str, footprint: &str, x: f32, y: f32) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: footprint.into(),
            designator: designator.into(),
            comment: "c".into(),
            pos: [Nm::from_mm(x as f64), Nm::from_mm(y as f64)],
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

    const DEMO_PNP: &str = "Designator,Comment,Footprint,Layer,Center-X(mm),Center-Y(mm),Rotation\n\
\"SW1\",\"Key\",\"KEY-SWITCH\",TopLayer,14.000,50.000,0\n\
\"SW2\",\"Key\",\"KEY-SWITCH\",TopLayer,66.000,50.000,0\n\
\"SW3\",\"Key\",\"KEY-SWITCH\",TopLayer,14.000,14.000,0\n\
\"SW4\",\"Key\",\"KEY-SWITCH\",TopLayer,66.000,14.000,0\n\
\"U1\",\"TIMER\",\"DIP-8\",TopLayer,40.000,40.000,0\n\
\"J1\",\"Header 4\",\"HDR-1x4\",TopLayer,40.000,16.000,90\n\
\"R1\",\"10k\",\"RES-0603\",TopLayer,24.000,34.000,0\n\
\"R2\",\"470\",\"RES-0603\",TopLayer,56.000,34.000,0\n\
\"C1\",\"100n\",\"CAP-0603\",TopLayer,34.000,28.000,90\n\
\"C2\",\"10u\",\"CAP-0603\",TopLayer,46.000,28.000,90\n\
\"D1\",\"LED\",\"LED-0805\",TopLayer,40.000,56.000,0\n\
\"H1\",\"Hole\",\"HOLE-3.2\",TopLayer,4.500,32.000,0\n\
\"H2\",\"Hole\",\"HOLE-3.2\",TopLayer,75.500,32.000,0\n";

    #[test]
    fn natural_order_compares_numbers_as_numbers() {
        use Ordering::*;
        assert_eq!(natural_cmp("R2", "R10"), Less);
        assert_eq!(natural_cmp("R9", "R10"), Less);
        assert_eq!(natural_cmp("C1", "C1A"), Less);
        assert_eq!(natural_cmp("C1A", "C2"), Less);
        assert_eq!(natural_cmp("SW10", "SW9"), Greater);
        assert_eq!(natural_cmp("R10", "R10"), Equal);
        assert_eq!(natural_cmp("R1", "R01"), Less);
        assert_eq!(natural_cmp("R100000000000000000000000000001", "R99"), Greater);
    }

    #[test]
    fn grouping_merges_same_value_and_footprint_with_natural_designators() {
        let p = project_with(vec![
            part("R10", "Resistor", "10k"),
            part("R2", "Resistor", "10k"),
            part("R1", "Resistor", "10k"),
            part("R3", "Resistor", "4k7"),
        ]);
        let lines = bom(&p, None);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].designators, vec!["R1", "R2", "R10"]);
        assert_eq!(lines[0].quantity, 3);
        assert_eq!(lines[0].value, "10k");
        assert_eq!(lines[0].footprint, "RES-0603");
        assert!(lines[0].fitted);
        assert_eq!(lines[1].designators, vec!["R3"]);
        assert_eq!(lines[1].value, "4k7");
    }

    #[test]
    fn grouping_separates_different_components_and_skips_power_symbols() {
        let mut a = part("R1", "Resistor", "10k");
        let mut b = part("R2", "Resistor", "10k");
        a.component = "Res A".into();
        b.component = "Res B".into();
        let g = part("GND1", "Ground Port", "");
        let p = project_with(vec![a, b, g]);
        let lines = bom(&p, None);
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| l.designators.len() == 1));
        assert!(lines.iter().all(|l| !l.designators.contains(&"GND1".to_string())));
    }

    #[test]
    fn variant_dnp_moves_part_to_a_not_fitted_line() {
        let mut p = project_with(vec![
            part("R1", "Resistor", "10k"),
            part("R2", "Resistor", "10k"),
            part("R10", "Resistor", "10k"),
        ]);
        p.add_variant("Prod").unwrap();
        p.set_fitted("Prod", "R2", false).unwrap();
        let v = p.variant("Prod").unwrap();
        let lines = bom(&p, Some(v));
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].designators, vec!["R1", "R10"]);
        assert_eq!(lines[0].quantity, 2);
        assert!(lines[0].fitted);
        assert_eq!(lines[1].designators, vec!["R2"]);
        assert!(!lines[1].fitted);
        // Without the variant everything is fitted.
        assert_eq!(bom(&p, None).len(), 1);
    }

    #[test]
    fn an_alternate_part_of_the_variant_replaces_the_component_in_the_bom() {
        let mut main = crate::library::builtin_components()[0].clone();
        main.name = "Main Part".into();
        main.footprints = vec!["FP-MAIN".into()];
        main.value = "10k".into();
        let mut alt = main.clone();
        alt.name = "Alt Part".into();
        alt.footprints = vec!["FP-ALT".into()];
        alt.value = "4k7".into();
        let lib = Library::in_memory(vec![main, alt], vec![], vec![], vec![]);
        let mut r1 = part("R1", "Resistor", "10k");
        r1.component = "Main Part".into();
        let mut r2 = part("R2", "Resistor", "10k");
        r2.component = "Main Part".into();
        let mut p = project_with(vec![r1, r2]);
        p.add_variant("Alt").unwrap();
        p.set_variant_alternate("Alt", "R2", Some("Alt Part".into())).unwrap();
        let lines = bom_with_lib(&p, p.variant("Alt"), Some(&lib));
        assert_eq!(lines.len(), 2);
        let r2_line = lines.iter().find(|l| l.designators == ["R2"]).unwrap();
        assert_eq!(r2_line.component, "Alt Part");
        assert_eq!(r2_line.footprint, "FP-ALT");
        assert_eq!(r2_line.value, "4k7");
        let r1_line = lines.iter().find(|l| l.designators == ["R1"]).unwrap();
        assert_eq!(r1_line.component, "Main Part");
        assert_eq!(r1_line.footprint, "FP-MAIN");
        // Without the variant both parts are the main part again, on one line.
        let plain = bom_with_lib(&p, None, Some(&lib));
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].component, "Main Part");
    }

    #[test]
    fn variant_value_override_changes_the_line_value() {
        let mut p = project_with(vec![part("R1", "Resistor", "10k"), part("R2", "Resistor", "10k")]);
        p.add_variant("Dev").unwrap();
        p.set_variant_param("Dev", "R2", "Value", "4k7").unwrap();
        let lines = bom(&p, p.variant("Dev"));
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].designators.as_slice(), lines[0].value.as_str()), (&["R1".to_string()][..], "10k"));
        assert_eq!((lines[1].designators.as_slice(), lines[1].value.as_str()), (&["R2".to_string()][..], "4k7"));
    }

    #[test]
    fn bom_footprint_comes_from_the_board_when_no_library_is_given() {
        let mut p = project_with(vec![part("R1", "Resistor", "10k")]);
        let mut pcb = crate::model::Pcb::default();
        pcb.footprints.push(fp("R1", "RES-0805", 10.0, 10.0));
        p.docs.push(Document {
            id: 2,
            name: "Test.PcbDoc".into(),
            kind: DocKind::Pcb(Box::new(pcb)),
        });
        assert_eq!(bom(&p, None)[0].footprint, "RES-0805");
    }

    #[test]
    fn bom_csv_has_header_and_quotes_fields() {
        let line = BomLine {
            designators: vec!["R1".into(), "R2".into()],
            quantity: 2,
            value: "a \"b\", c".into(),
            footprint: "RES-0603".into(),
            component: String::new(),
            description: "x".into(),
            params: vec![],
            fitted: false,
            dnp: false,
        };
        let csv = bom_csv(&[line]);
        let mut rows = csv.lines();
        assert_eq!(rows.next(), Some("Designators,Quantity,Value,Footprint,Component,Description,Fitted,Note"));
        assert_eq!(rows.next(), Some("\"R1, R2\",2,\"a \"\"b\"\", c\",\"RES-0603\",\"\",\"x\",false,"));
        assert_eq!(rows.next(), None);
    }

    #[test]
    fn pnp_without_variant_is_unchanged_on_the_demo_board() {
        assert_eq!(pnp_csv(&demo_pcb(), None), DEMO_PNP);
    }

    #[test]
    fn pnp_is_measured_from_the_display_origin_with_y_up() {
        // U1 sits at board (40, 24) with y down. Default origin: the bottom-left corner (0, 64), so
        // it is at (40, 40) with y up, as the demo CSV shows.
        let pcb = demo_pcb();
        let u1 = |csv: &str| csv.lines().find(|l| l.starts_with("\"U1\"")).unwrap().to_string();
        assert!(u1(&pnp_csv(&pcb, None)).contains(",40.000,40.000,0"), "{}", u1(&pnp_csv(&pcb, None)));
        // The person sets the origin at board (10, 50): U1 is then 30 mm right and 26 mm above it.
        let mut set = demo_pcb();
        crate::pcb_geom::origin::set_origin(&mut set, [crate::units::Nm::from_mm(10.0), crate::units::Nm::from_mm(50.0)]);
        assert!(u1(&pnp_csv(&set, None)).contains(",30.000,26.000,0"), "{}", u1(&pnp_csv(&set, None)));
    }

    #[test]
    fn pnp_variant_leaves_out_not_fitted_designators() {
        let mut p = Project::new("Test.PrjPcb".into());
        p.add_variant("Prod").unwrap();
        p.set_fitted("Prod", "R2", false).unwrap();
        let csv = pnp_csv(&demo_pcb(), p.variant("Prod"));
        assert!(!csv.lines().any(|l| l.starts_with("\"R2\",")));
        assert!(csv.lines().any(|l| l.starts_with("\"R1\",")));
        assert_eq!(csv.lines().count(), demo_pcb().footprints.len());
        assert_eq!(pnp_csv(&demo_pcb(), p.variant("Prod")).lines().count(), DEMO_PNP.lines().count() - 1);
    }

    #[test]
    fn variant_types_decide_the_bom_and_the_pick_and_place() {
        let mut p = project_with(vec![
            part("R1", "Resistor", "10k"),
            part("R2", "Resistor", "10k"),
            part("R3", "Resistor", "10k"),
        ]);
        if let DocKind::Sheet(s) = &mut p.docs[0].kind {
            s.parts[2].bom_type = PartType::DoNotPlace; // R3 is DNP in the base
        }
        p.add_variant("Alt").unwrap();
        p.set_variant_kind("Alt", "R1", Some(PartType::NotInBom)).unwrap();
        p.set_variant_kind("Alt", "R2", Some(PartType::DoNotPlace)).unwrap();
        p.set_variant_kind("Alt", "R3", Some(PartType::Standard)).unwrap();
        let v = p.variant("Alt");
        let lines = bom(&p, v);
        let all: Vec<&String> = lines.iter().flat_map(|l| &l.designators).collect();
        assert!(!all.iter().any(|d| *d == "R1"), "Not in BOM in the variant is left out");
        let r2 = lines.iter().find(|l| l.designators == vec!["R2".to_string()]).expect("R2 line");
        assert!(r2.dnp && !r2.fitted, "DNP in the variant: listed, marked, not fitted");
        let r3 = lines.iter().find(|l| l.designators == vec!["R3".to_string()]).expect("R3 line");
        assert!(!r3.dnp && r3.fitted, "a base DNP part the variant fits is a normal line");
        assert_eq!(dnp_designators(&p, v), vec!["R2".to_string()]);
        assert_eq!(dnp_designators(&p, None), vec!["R3".to_string()]);
        let pnp = pnp_csv_skip(&demo_pcb(), v, &dnp_designators(&p, v));
        assert!(!pnp.lines().any(|l| l.starts_with("\"R2\",")));
    }

    #[test]
    fn part_types_in_the_bom_and_pick_and_place() {
        let mut p = project_with(vec![
            part("R1", "Resistor", "10k"),
            part("R2", "Resistor", "10k"),
            part("R3", "Resistor", "10k"),
        ]);
        if let DocKind::Sheet(s) = &mut p.docs[0].kind {
            s.parts[1].bom_type = PartType::DoNotPlace;
            s.parts[2].bom_type = PartType::NotInBom;
        }
        let lines = bom(&p, None);
        let all: Vec<&String> = lines.iter().flat_map(|l| &l.designators).collect();
        assert!(!all.iter().any(|d| *d == "R3"), "Not in BOM is left out");
        let dnp = lines.iter().find(|l| l.designators == vec!["R2".to_string()]).expect("DNP line");
        assert!(dnp.dnp, "Do Not Place stays in the BOM, marked");
        assert!(!lines.iter().find(|l| l.designators == vec!["R1".to_string()]).expect("R1").dnp);
        let csv = bom_csv(&lines);
        assert!(csv.lines().any(|l| l.starts_with("\"R2\"") && l.ends_with(",DNP")), "{csv}");
        // Pick&Place: the Do Not Place designators are skipped, Not in BOM ones are still mounted.
        assert_eq!(dnp_designators(&p, None), vec!["R2".to_string()]);
        let pnp = pnp_csv_skip(&demo_pcb(), None, &["R2".to_string()]);
        assert!(!pnp.lines().any(|l| l.starts_with("\"R2\",")));
        assert_eq!(pnp.lines().count(), DEMO_PNP.lines().count() - 1);
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;
    use crate::model::{demo_pcb, demo_workspace, PnpSide};

    fn demo_project() -> Project {
        demo_workspace().projects.into_iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    fn cols(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_default_columns_are_the_csv_as_before() {
        let lines = bom(&demo_project(), None);
        let all = bom_csv_columns(&lines, &[]);
        assert_eq!(all, bom_csv(&lines));
        assert!(all.starts_with("Designators,Quantity,Value,Footprint,Component,Description,Fitted,Note\n"));
    }

    #[test]
    fn a_column_left_out_is_not_written() {
        let lines = bom(&demo_project(), None);
        let csv = bom_csv_columns(&lines, &cols(&["Designators", "Value"]));
        assert_eq!(csv.lines().next(), Some("Designators,Value"));
        assert!(!csv.contains("Footprint") && !csv.contains("Fitted"), "{csv}");
        assert_eq!(csv.lines().count(), lines.len() + 1, "one line per BOM line and the header");
    }

    #[test]
    fn the_columns_come_in_the_given_order_and_unknown_names_are_dropped() {
        let lines = bom(&demo_project(), None);
        let csv = bom_csv_columns(&lines, &cols(&["Value", "Nope", "Designators"]));
        assert_eq!(csv.lines().next(), Some("Value,Designators"));
    }

    #[test]
    fn ungrouped_lines_hold_one_designator_each() {
        let lines = bom(&demo_project(), None);
        let parts: usize = lines.iter().map(|l| l.designators.len()).sum();
        let single = ungroup(&lines);
        assert_eq!(single.len(), parts, "every designator on its own line");
        assert!(single.iter().all(|l| l.quantity == 1 && l.designators.len() == 1));
    }

    #[test]
    fn pick_and_place_sides_split_the_rows() {
        let pcb = demo_pcb();
        let rows = |side: Option<PnpSide>| {
            let style = PnpStyle { side, ..Default::default() };
            pnp_csv_with(&pcb, None, &[], &style).lines().count() - 1
        };
        let both = rows(None);
        assert_eq!(both, rows(Some(PnpSide::Both)));
        assert_eq!(rows(Some(PnpSide::Top)) + rows(Some(PnpSide::Bottom)), both, "top and bottom make all");
        let top = pnp_csv_with(
            &pcb,
            None,
            &[],
            &PnpStyle {
                side: Some(PnpSide::Top),
                ..Default::default()
            },
        );
        assert!(!top.contains("BottomLayer"), "a top-only list has no bottom part");
    }

    #[test]
    fn pick_and_place_columns_separator_and_inches() {
        let pcb = demo_pcb();
        let style = PnpStyle {
            columns: cols(&["Designator", "Center-X(mm)"]),
            separator: ";".into(),
            side: None,
            inch: false,
        };
        let csv = pnp_csv_with(&pcb, None, &[], &style);
        assert_eq!(csv.lines().next(), Some("Designator;Center-X(mm)"));
        let inch = pnp_csv_with(
            &pcb,
            None,
            &[],
            &PnpStyle {
                inch: true,
                ..Default::default()
            },
        );
        assert!(inch.lines().next().unwrap().contains("Center-X(in)"), "{inch}");
        assert!(inch.lines().nth(1).unwrap().contains('.'), "a centre in inches");
        assert_eq!(pnp_csv_skip(&pcb, None, &[]), pnp_csv_with(&pcb, None, &[], &PnpStyle::default()));
    }
}
