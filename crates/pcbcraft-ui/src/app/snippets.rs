//! Snippets: a reusable block taken from a schematic and/or a board, kept in the general
//! library (`StoreKind::Snippets`) and pasted back into designs.
//!
//! A snippet stores its schematic part and its board part relative to their own origins: the
//! schematic part has its top-left corner at (0, 0) in sheet units, the board part has the origin
//! `Snippet::origin` (the top-left corner of its objects, nm) subtracted. Pasting puts that corner at
//! the chosen point. Parts get new uids and new designators (the prefix is kept, the number is the
//! next free one). Board nets are mapped by name: a net of the same name on the target board is used,
//! otherwise a new net is made. Footprint `sch_uid` links are dropped (they name the source schematic).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use emath::vec2;

use crate::model::{NetClass, NetId, Pcb, Sheet, Snippet};
use crate::pcb::selection::{self as psel, ClipItem};
use crate::pcb::PcbSel;
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use crate::sheet::selection as ssel;
use crate::sheet_geom::Sel;
use crate::units::{pt_from_mm_f32, Nm, Pt};

/// Millimetres per schematic unit (10 mil).
pub const SHEET_UNIT_MM: f32 = 0.254;
/// Margin (sheet units) around the selected schematic parts that takes the wires and labels among them.
pub const SHEET_MARGIN: f32 = 10.0;
/// Margin (mm) around the selected footprints that takes the copper and keep-outs among them.
pub const BOARD_MARGIN_MM: f32 = 1.0;

/// Schematic objects of a snippet: the given selection, relative to its top-left corner.
pub fn sheet_snippet(sheet: &Sheet, set: &[Sel], description: &str) -> Result<Snippet, String> {
    let set: Vec<Sel> = set.iter().copied().filter(|s| *s != Sel::None).collect();
    if set.is_empty() {
        return Err("Nothing selected on the schematic".into());
    }
    let mut clip = ssel::extract(sheet, &set);
    let all = ssel::all_objects(&clip);
    let bb = ssel::selection_bbox(&clip, &all).ok_or("The schematic selection is empty")?;
    ssel::move_group(&mut clip, &all, vec2(-bb.min.x, -bb.min.y));
    for p in &mut clip.parts {
        p.uid = 0;
    }
    Ok(Snippet {
        description: description.into(),
        sheet: Some(clip),
        pcb: None,
        origin: [Nm::ZERO; 2],
    })
}

/// Board objects of a snippet: the given selection, relative to its top-left corner (`origin`).
pub fn board_snippet(pcb: &Pcb, sels: &[PcbSel], description: &str) -> Result<Snippet, String> {
    let items = psel::copy_objects(pcb, sels);
    if items.is_empty() {
        return Err("Nothing selected on the board".into());
    }
    let mut scratch = psel::scratch_board(&items);
    let mut used: BTreeSet<NetId> = BTreeSet::new();
    for it in &items {
        used.extend(item_nets(it));
    }
    used.remove(&NetId::NONE);
    scratch.nets = pcb.nets.iter().filter(|n| used.contains(&n.id)).cloned().collect();
    scratch.net_classes = pcb.net_classes.clone();
    for f in &mut scratch.footprints {
        f.uid = 0;
        f.sch_uid = 0;
    }
    let all = psel::all_objects(&scratch);
    let bb = psel::selection_bbox(&scratch, &all).ok_or("The board selection is empty")?;
    let origin = pt_from_mm_f32([bb.min.x, bb.min.y]);
    psel::translate_all(&mut scratch, &all, [Nm::ZERO - origin[0], Nm::ZERO - origin[1]]);
    Ok(Snippet {
        description: description.into(),
        sheet: None,
        pcb: Some(scratch),
        origin,
    })
}

/// The schematic objects with a designator in `designators`, plus the wires, labels and other
/// objects lying among them (inside their box grown by `SHEET_MARGIN`). Other parts are not taken.
pub fn sheet_selection_by_designators(sheet: &Sheet, designators: &[String]) -> Vec<Sel> {
    let parts: Vec<Sel> = sheet
        .parts
        .iter()
        .enumerate()
        .filter(|(_, p)| designators.contains(&p.designator))
        .map(|(i, _)| Sel::Part(i))
        .collect();
    let Some(bb) = ssel::selection_bbox(sheet, &parts) else {
        return vec![];
    };
    let m = SHEET_MARGIN;
    let mut out = parts;
    for s in ssel::objects_in_rect(sheet, bb.min - vec2(m, m), bb.max + vec2(m, m), false) {
        if !matches!(s, Sel::Part(_)) && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// The board objects with a designator in `designators`, plus the copper and keep-outs lying among
/// them (inside their box grown by `BOARD_MARGIN_MM`). Other footprints are not taken.
pub fn board_selection_by_designators(pcb: &Pcb, designators: &[String]) -> Vec<PcbSel> {
    let fps: Vec<PcbSel> = pcb
        .footprints
        .iter()
        .enumerate()
        .filter(|(_, f)| designators.contains(&f.designator))
        .map(|(i, _)| PcbSel::Fp(i))
        .collect();
    let Some(bb) = psel::selection_bbox(pcb, &fps) else {
        return vec![];
    };
    let m = BOARD_MARGIN_MM;
    let mut out = fps;
    for s in psel::objects_in_rect(pcb, bb.min - vec2(m, m), bb.max + vec2(m, m), false) {
        if !matches!(s, PcbSel::Fp(_)) && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// Nets referenced by a clipboard item.
fn item_nets(it: &ClipItem) -> Vec<NetId> {
    match it {
        ClipItem::Fp(f, _) => f.pad_nets.iter().map(|(_, n)| *n).collect(),
        ClipItem::Track(t) => vec![t.net],
        ClipItem::Via(v) => vec![v.net],
        ClipItem::Arc(a) => vec![a.net],
        ClipItem::Fill(f) => vec![f.net],
        ClipItem::Region(r) => vec![r.net],
        ClipItem::Pour(p) => vec![p.net],
        _ => vec![],
    }
}

/// Applies `map` to every net of a clipboard item.
fn remap_nets(it: &mut ClipItem, map: &dyn Fn(NetId) -> NetId) {
    match it {
        ClipItem::Fp(f, _) => {
            for (_, n) in &mut f.pad_nets {
                *n = map(*n);
            }
        }
        ClipItem::Track(t) => t.net = map(t.net),
        ClipItem::Via(v) => v.net = map(v.net),
        ClipItem::Arc(a) => a.net = map(a.net),
        ClipItem::Fill(f) => f.net = map(f.net),
        ClipItem::Region(r) => r.net = map(r.net),
        ClipItem::Pour(p) => p.net = map(p.net),
        _ => {}
    }
}

/// Pastes the board part of a snippet with its origin at `at` (nm). Nets are mapped by name: the
/// target's net of the same name, else a new net (its class is kept when the board has it). Returns
/// the new objects; no undo step is recorded (the caller does that).
pub fn paste_into_board(pcb: &mut Pcb, snip: &Pcb, at: Pt) -> Vec<PcbSel> {
    let mut items = psel::copy_objects(snip, &psel::all_objects(snip));
    for c in &snip.net_classes {
        if !pcb.net_classes.iter().any(|x| x.name == c.name) {
            pcb.net_classes.push(c.clone());
        }
    }
    pcb.ensure_net_classes();
    let mut map: BTreeMap<NetId, NetId> = BTreeMap::new();
    for n in &snip.nets {
        let class = if pcb.net_classes.iter().any(|c| c.name == n.class) {
            n.class.clone()
        } else {
            NetClass::DEFAULT.to_string()
        };
        let id = pcb.add_net(&n.name, &class);
        map.insert(n.id, id);
    }
    let remap = |x: NetId| {
        if x.is_none() {
            x
        } else {
            map.get(&x).copied().unwrap_or(NetId::NONE)
        }
    };
    for it in &mut items {
        remap_nets(it, &remap);
    }
    psel::place_items(pcb, &items, at)
}

/// Pastes the schematic part of a snippet with its top-left corner at `at` (sheet units). Parts get
/// new uids and the next free designators of their prefix, numbered after `others` (the designators of the
/// other sheets of the project). Returns the new objects.
pub fn paste_into_sheet(sheet: &mut Sheet, snip: &Sheet, at: [f32; 2], others: &[String]) -> Vec<Sel> {
    ssel::append(sheet, snip, vec2(at[0], at[1]), others)
}

/// Saves a snippet into the general library as item `name` (a user item of that name is replaced).
pub fn save(dir: &Path, name: &str, description: &str, snip: &Snippet) -> Result<(), String> {
    let name = name.trim().to_string();
    let data = serde_json::to_value(snip).map_err(|e| e.to_string())?;
    store::save_item(
        dir,
        StoreKind::Snippets,
        StoreItem {
            folder: String::new(),
            name,
            description: description.into(),
            data,
        },
    )
}

/// The snippet called `name` in the general library.
pub fn load(dir: &Path, name: &str) -> Result<Snippet, String> {
    let item = store::items(dir, StoreKind::Snippets)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("No snippet called '{name}'"))?;
    serde_json::from_value(item.data).map_err(|e| format!("snippet '{name}': {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::model::*;
    use crate::netlist::{eco, extract};
    use crate::sheet_geom::Sel;
    use std::path::PathBuf;

    fn lib() -> Library {
        Library::open(PathBuf::from("/nonexistent-pcbcraft-snippet-test"), false)
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-snippets-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn res(uid: u64, des: &str, x: f32, y: f32) -> Part {
        Part {
            uid,
            symbol: "Resistor".into(),
            pos: [x, y],
            rot: 0,
            designator: des.into(),
            value: "10k".into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        }
    }

    /// A sheet with R1 and R2 joined by a wire and a label SIG.
    fn child() -> Sheet {
        let mut s = Sheet {
            parts: vec![res(10, "R1", 50.0, 0.0), res(11, "R2", 150.0, 0.0)],
            ..Sheet::default()
        };
        s.wires = vec![Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[70.0, 0.0], [130.0, 0.0]],
        }];
        s.labels = vec![NetLabel {
            locked: false,
            rot: 0,
            pos: [70.0, 0.0],
            text: "SIG".into(),
            style: None,
        }];
        s.ensure_defs();
        s
    }

    /// The sheet entry "IN" of a repeated sheet symbol: the nets of the entry join across channels.
    fn in_entry() -> SheetEntry {
        SheetEntry {
            name: "IN".into(),
            side: EntrySide::Left,
            offset: 20.0,
            io: PortIo::default(),
            len: None,
        }
    }

    fn doc(id: u64, name: &str, s: Sheet) -> Document {
        Document {
            id,
            name: name.into(),
            kind: DocKind::Sheet(Box::new(s)),
        }
    }

    /// Top sheet with two sheet symbols S1 and S2 placing `Child.SchDoc`, each with R1 and R2.
    fn two_instance_project() -> Project {
        let mut top = Sheet::default();
        top.sheet_symbols = vec![
            SheetSymbol {
                locked: false,
                pos: [100.0, 100.0],
                size: [60.0, 40.0],
                designator: "S1".into(),
                child: "Child.SchDoc".into(),
                entries: vec![in_entry()],
                colours: Default::default(),
                link: Default::default(),
            },
            SheetSymbol {
                locked: false,
                pos: [100.0, 300.0],
                size: [60.0, 40.0],
                designator: "S2".into(),
                child: "Child.SchDoc".into(),
                entries: vec![in_entry()],
                colours: Default::default(),
                link: Default::default(),
            },
        ];
        Project {
            docs: vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child())],
            ..Project::new("Test.PrjPcb".into())
        }
    }

    /// Single-instance project: R1 and R2 on the board, nets IN (a sheet entry) and SIG.
    fn single_project() -> Project {
        let mut top = Sheet::default();
        top.sheet_symbols = vec![SheetSymbol {
            locked: false,
            pos: [100.0, 100.0],
            size: [60.0, 40.0],
            designator: "S1".into(),
            child: "Child.SchDoc".into(),
            entries: vec![in_entry()],
            colours: Default::default(),
            link: Default::default(),
        }];
        Project {
            docs: vec![doc(1, "Top.SchDoc", top), doc(2, "Child.SchDoc", child())],
            ..Project::new("Test.PrjPcb".into())
        }
    }

    fn board_from(project: &Project) -> Pcb {
        let nl = extract(project, &lib());
        let mut pcb = Pcb::default();
        let changes = eco::diff(&nl, &pcb);
        eco::apply(&mut pcb, &changes, &nl, &lib());
        pcb
    }

    fn fp_index(pcb: &Pcb, des: &str) -> usize {
        pcb.footprints
            .iter()
            .position(|f| f.designator == des)
            .unwrap_or_else(|| panic!("no footprint {des}"))
    }

    #[test]
    fn board_snippet_round_trip_maps_nets_and_reannotates() {
        // Source: the S1 channel of the two-instance design, with a track on its local net.
        let mut src = board_from(&two_instance_project());
        let (a, b) = (fp_index(&src, "R1_A"), fp_index(&src, "R2_A"));
        src.footprints[a].pos = [Nm::from_mm(20.0), Nm::from_mm(20.0)];
        src.footprints[b].pos = [Nm::from_mm(30.0), Nm::from_mm(20.0)];
        let sig = src.net_by_name("SIG_A").unwrap();
        let pa = src.footprints[a].pos;
        let pb = src.footprints[b].pos;
        src.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![pa, pb],
            net: sig,
        });

        let sels = board_selection_by_designators(&src, &["R1_A".into(), "R2_A".into()]);
        assert!(sels.contains(&PcbSel::Track(src.tracks.len() - 1)), "the track between the parts is taken");
        let snip = board_snippet(&src, &sels, "pair").unwrap();

        // Save, load back, paste into a board with R1 and R2 already (single instance).
        let dir = temp_dir("board");
        save(&dir, "Pair", "pair of resistors", &snip).unwrap();
        let loaded = load(&dir, "Pair").unwrap();
        let mut dst = board_from(&single_project());
        let before = dst.footprints.len();
        let added = paste_into_board(&mut dst, loaded.pcb.as_ref().unwrap(), [Nm::from_mm(50.0), Nm::from_mm(50.0)]);
        assert_eq!(dst.footprints.len(), before + 2);
        assert!(added.len() >= 3, "two parts and the track");

        // Designators: the prefix is kept and the numbers are free (R1, R2 were taken).
        let mut des: Vec<&str> = dst.footprints.iter().map(|f| f.designator.as_str()).collect();
        des.sort();
        assert_eq!(des, vec!["R1", "R2", "R3", "R4"]);

        // Nets: SIG_A is a new net on the target, the copper follows it, and the target's own SIG net
        // is untouched.
        let new_r3 = dst.footprints.iter().position(|f| f.designator == "R3").unwrap();
        let sig_dst = dst.net_by_name("SIG_A").expect("new net for the copied local net");
        assert_eq!(dst.pad_net(&dst.footprints[new_r3], "2"), sig_dst);
        assert_eq!(dst.tracks.last().unwrap().net, sig_dst);
        assert!(dst.net_by_name("SIG").is_some(), "the target's own SIG net is kept");
        // The snippet's corner is at (50, 50) mm: the pasted parts are near there.
        let min_x = dst
            .footprints
            .iter()
            .filter(|f| f.designator == "R3" || f.designator == "R4")
            .map(|f| f.pos[0].mm())
            .fold(f32::MAX, f32::min);
        assert!(min_x > 49.0, "pasted at 50 mm, got {min_x}");

        // A second paste uses the net of the same name instead of making another one.
        paste_into_board(&mut dst, loaded.pcb.as_ref().unwrap(), [Nm::from_mm(80.0), Nm::from_mm(50.0)]);
        assert_eq!(dst.nets.iter().filter(|n| n.name == "SIG_A").count(), 1);
        let r5 = dst.footprints.iter().position(|f| f.designator == "R5").expect("R5 is the next free number");
        assert_eq!(dst.pad_net(&dst.footprints[r5], "2"), sig_dst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sheet_snippet_round_trip_reannotates_designators() {
        let sheet = child();
        let sels = sheet_selection_by_designators(&sheet, &["R1".into(), "R2".into()]);
        assert!(sels.iter().any(|s| matches!(s, Sel::Wire(_))), "the wire between them is taken");
        assert!(sels.iter().any(|s| matches!(s, Sel::Label(_))), "the label among them is taken");
        let snip = sheet_snippet(&sheet, &sels, "pair").unwrap();

        let dir = temp_dir("sheet");
        save(&dir, "Pair", "", &snip).unwrap();
        let loaded = load(&dir, "Pair").unwrap();
        let clip = loaded.sheet.unwrap();
        // Relative to the top-left corner of the snippet.
        let min_x = clip.parts.iter().map(|p| p.pos[0]).fold(f32::MAX, f32::min);
        // The snippet's own box (pins included) starts at (0, 0).
        let bb = ssel::selection_bbox(&clip, &ssel::all_objects(&clip)).unwrap();
        assert!(bb.min.x.abs() < 1e-3 && bb.min.y.abs() < 1e-3, "origin at the corner, got {:?}", bb.min);
        assert!(min_x > 0.0);

        // Paste into a sheet that already has R1 and R2 at other places.
        let mut target = child();
        let n_before = target.parts.len();
        let added = paste_into_sheet(&mut target, &clip, [400.0, 200.0], &[]);
        assert_eq!(target.parts.len(), n_before + 2);
        let mut des: Vec<&str> = target.parts.iter().map(|p| p.designator.as_str()).collect();
        des.sort();
        assert_eq!(des, vec!["R1", "R2", "R3", "R4"]);
        let r3 = target.parts.iter().find(|p| p.designator == "R3").unwrap();
        // Moved as a block: R4 keeps its distance to R3 (100 units in the source sheet).
        let r4 = target.parts.iter().find(|p| p.designator == "R4").unwrap();
        assert_eq!(r4.pos[0] - r3.pos[0], 100.0);
        assert_eq!(r4.pos[1], r3.pos[1]);
        assert!(r3.pos[0] > 400.0 && r3.pos[1] > 200.0, "pasted near (400, 200), at {:?}", r3.pos);
        assert_eq!(r3.uid, 0, "pasted parts get new uids");
        assert!(added.len() >= 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_selections_are_refused() {
        let sheet = child();
        assert!(sheet_snippet(&sheet, &[], "").is_err());
        let pcb = Pcb::default();
        assert!(board_snippet(&pcb, &[], "").is_err());
    }
}
