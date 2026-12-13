//! The PCB Active Bar of the document toolbar (drawn by `toolbar.rs`): its groups, their order
//! and their drop-down entries, after the reference's PCB Active Bar (`INDEX.md` §4.3). An entry
//! the app doesn't have yet is listed greyed out. The schematic bar's groups are in `toolbar_sch.rs`.
//! Shortcuts come from `keys.rs` through the names of the menu entries.

use super::draw_cmds::{self, DrawCmd};
use super::*;
use crate::pcb::PcbTool;
use crate::sheet::ObjTool;

/// An entry that runs a PCB tool.
fn tool(name: &str, icon: CI, t: PcbTool, cur: Option<PcbTool>) -> Entry {
    Entry {
        name: name.into(),
        icon,
        act: Some(Box::new(move || Action::SetPcbTool(t))),
        active: cur == Some(t),
        sep_before: false,
        enabled: true,
    }
}

/// An entry that runs a command.
fn run(name: &str, icon: CI, f: fn() -> Action) -> Entry {
    Entry {
        name: name.into(),
        icon,
        act: Some(Box::new(f)),
        active: false,
        sep_before: false,
        enabled: true,
    }
}

/// The same entry with a separator line above it in the drop-down.
fn sep(mut e: Entry) -> Entry {
    e.sep_before = true;
    e
}

/// The same entry greyed when `on` is false (a command that needs a selection).
fn enabled_if(mut e: Entry, on: bool) -> Entry {
    e.enabled = on;
    e
}

fn group(name: &'static str, icon: CI, entries: Vec<Entry>) -> Group {
    Group {
        name,
        icon,
        entries,
        marker: true,
    }
}

/// The groups of the PCB Active Bar, in bar order. `cur` is the tool in use (its entry is marked); `two_fp`: exactly
/// two components are selected (Create xSignals From Selected Components).
pub(super) fn groups(cur: Option<PcbTool>, two_fp: bool) -> Vec<Group> {
    use PcbTool as T;
    let pcb = CI::Pcb;

    vec![
        // The view and origin commands sit with Select / Move (Fit Document is View > Fit Document; the origin
        // commands left the old Board & Stackup group).
        group(
            "Select",
            pcb(T::Select),
            vec![
                tool("Select / Move", pcb(T::Select), T::Select, cur),
                run("Fit Document", CI::Ui(Icon::ZoomArea), || Action::Fit(Fit::Paper)),
                run("Set Origin", CI::Stack, || Action::SetOrigin),
                run("Reset Origin", CI::Stack, || Action::ResetOrigin),
            ],
        ),
        group(
            "Routing",
            pcb(T::Route),
            vec![
                tool("Interactive Routing", pcb(T::Route), T::Route, cur),
                tool("Interactive Differential Pair Routing", CI::DiffRoute, T::DiffRoute, cur),
                tool("Interactive Length Tuning", CI::Tune, T::Tune, cur),
                tool("Interactive Diff Pair Length Tuning", CI::DiffTune, T::DiffTune, cur),
                sep(run("Auto Route All...", pcb(T::Route), || Action::AutoRouteDialog)),
                run("Auto Route Selected", pcb(T::Route), || Action::AutoRouteSelected),
                run("Route Bus...", CI::DiffRoute, || Action::RouteBusDialog),
                sep(run("Fanout Selected Components", CI::Pad, || Action::FanoutSelected(false))),
                run("BGA Escape Selected Component", CI::Pad, || Action::FanoutSelected(true)),
                sep(run("Gloss Selected", CI::Gloss, || Action::GlossSelected(false))),
                run("Retrace Selected", CI::Retrace, || Action::GlossSelected(true)),
                run("Clean Up Tracks", CI::Tune, || Action::CleanUpTracks),
                run("Equalize Net Lengths", CI::DiffTune, || Action::EqualizeLengths),
                run("Slice Tracks...", CI::Unroute, || Action::SliceTracksDialog),
                sep(run("Un-Route Net", CI::Unroute, || Action::Unroute(pcb::Unroute::Net))),
                run("Un-Route Component", CI::Unroute, || Action::Unroute(pcb::Unroute::Component)),
                run("Un-Route Connection", CI::Unroute, || Action::Unroute(pcb::Unroute::Connection)),
                run("Un-Route All", CI::Unroute, || Action::UnrouteAllConfirm),
                // From the old Rules group: it works on exactly two selected components.
                sep(enabled_if(
                    run("Create xSignals From Selected Components", CI::Rules, || Action::CreateXSignalsSelected),
                    two_fp,
                )),
            ],
        ),
        group(
            "Via/Hole",
            pcb(T::Via),
            vec![
                tool("Via", pcb(T::Via), T::Via, cur),
                tool("Hole", pcb(T::Hole), T::Hole, cur),
                run("Add Stitching to Net...", CI::Stitch, || Action::StitchDialog),
                run("Teardrops...", CI::Teardrop, || Action::TeardropsDialog),
                run("Add Shielding to Net...", CI::Stitch, || Action::ShieldDialog),
                run("Stitching Groups...", CI::Stitch, || Action::ViaGroupsList(dlg_stitching::GroupKind::Stitching)),
                run("Shielding Groups...", CI::Stitch, || Action::ViaGroupsList(dlg_stitching::GroupKind::Shielding)),
            ],
        ),
        // The keep-out and the room (the old Shapes menu's room) sit here too, as the bar has no button for them.
        group(
            "Polygon",
            pcb(T::Pour),
            vec![
                tool("Polygon", pcb(T::Pour), T::Pour, cur),
                tool("Polygon Cutout", pcb(T::PourCutout), T::PourCutout, cur),
                tool("Keepout", pcb(T::KeepOut), T::KeepOut, cur),
                tool("Polygon Shaped Room", pcb(T::Room), T::Room, cur),
                run("Repour All", CI::Repour, || Action::RepourAll),
            ],
        ),
        group(
            "Measure",
            pcb(T::Measure),
            // Measure Angle has no icon of its own yet: it shows the Measure icon.
            vec![
                tool("Measure", pcb(T::Measure), T::Measure, cur),
                tool("Measure Angle", pcb(T::MeasureAngle), T::MeasureAngle, cur),
                tool("Dimension", pcb(T::Dimension), T::Dimension, cur),
            ],
        ),
        group(
            "Text",
            pcb(T::Text),
            vec![tool("Text", pcb(T::Text), T::Text, cur), tool("Note", CI::Obj(ObjTool::Note), T::Note, cur)],
        ),
        // The drawing commands of every canvas, in their one order and with their one set of icons (`draw_cmds`). The
        // copper fill and solid region are the filled rectangle and the filled closed line on a copper layer.
        group(
            "Line/Graphics",
            CI::Draw(DrawCmd::Line),
            draw_cmds::ALL.iter().map(|&c| tool(c.name(), CI::Draw(c), c.board_tool(), cur)).collect(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::obj_shapes::ShapeTool;

    /// The Line/Graphics group is the shared list of drawing commands, with their icons; Fill, Solid Region,
    /// Polygon and Round Rectangle are no separate entries any more.
    #[test]
    fn the_line_graphics_group_lists_the_shared_drawing_commands() {
        let gs = groups(None, false);
        let g = gs.iter().find(|g| g.name == "Line/Graphics").unwrap();
        assert_eq!(g.entries.len(), draw_cmds::ALL.len());
        for (e, c) in g.entries.iter().zip(draw_cmds::ALL) {
            assert_eq!(e.name, c.name());
            assert!(matches!(e.icon, CI::Draw(d) if d == c), "{} is not painted by draw_cmds", e.name);
            assert!(
                matches!((e.act.as_ref().unwrap())(), Action::SetPcbTool(t) if t == c.board_tool()),
                "{}",
                e.name
            );
        }
        for old in [
            PcbTool::Fill,
            PcbTool::Region,
            PcbTool::Shape(ShapeTool::Polygon),
            PcbTool::Shape(ShapeTool::RoundRect),
        ] {
            assert!(
                !g.entries
                    .iter()
                    .any(|e| matches!((e.act.as_ref().unwrap())(), Action::SetPcbTool(t) if t == old)),
                "{old:?} is still listed"
            );
        }
    }

    /// The groups of the PCB Active Bar in bar order, with the names of their drop-down entries.
    const REF: &[(&str, &[&str])] = &[
        ("Select", &["Select / Move", "Fit Document", "Set Origin", "Reset Origin"]),
        (
            "Routing",
            &[
                "Interactive Routing",
                "Interactive Differential Pair Routing",
                "Interactive Length Tuning",
                "Interactive Diff Pair Length Tuning",
                "Auto Route All...",
                "Auto Route Selected",
                "Route Bus...",
                "Fanout Selected Components",
                "BGA Escape Selected Component",
                "Gloss Selected",
                "Retrace Selected",
                "Clean Up Tracks",
                "Equalize Net Lengths",
                "Slice Tracks...",
                "Un-Route Net",
                "Un-Route Component",
                "Un-Route Connection",
                "Un-Route All",
                "Create xSignals From Selected Components",
            ],
        ),
        (
            "Via/Hole",
            &[
                "Via",
                "Hole",
                "Add Stitching to Net...",
                "Teardrops...",
                "Add Shielding to Net...",
                "Stitching Groups...",
                "Shielding Groups...",
            ],
        ),
        ("Polygon", &["Polygon", "Polygon Cutout", "Keepout", "Polygon Shaped Room", "Repour All"]),
        ("Measure", &["Measure", "Measure Angle", "Dimension"]),
        ("Text", &["Text", "Note"]),
        (
            "Line/Graphics",
            &["Line", "Rectangle", "Arc", "Elliptical Arc", "Circle", "Ellipse", "Bezier", "Image"],
        ),
    ];

    /// The entries the app has an action for (all others are greyed out). The Line/Graphics group
    /// has no greyed entry.
    fn enabled_names() -> Vec<&'static str> {
        REF.iter().flat_map(|r| r.1.iter().copied()).collect()
    }

    /// Each board entry maps to its action: the check of every entry name.
    fn action_check(name: &str) -> Option<fn(&Action) -> bool> {
        Some(match name {
            "Select / Move" => |a| matches!(a, Action::SetPcbTool(PcbTool::Select)),
            "Fit Document" => |a| matches!(a, Action::Fit(Fit::Paper)),
            "Set Origin" => |a| matches!(a, Action::SetOrigin),
            "Reset Origin" => |a| matches!(a, Action::ResetOrigin),
            "Create xSignals From Selected Components" => |a| matches!(a, Action::CreateXSignalsSelected),
            "Interactive Routing" => |a| matches!(a, Action::SetPcbTool(PcbTool::Route)),
            "Interactive Differential Pair Routing" => |a| matches!(a, Action::SetPcbTool(PcbTool::DiffRoute)),
            "Interactive Length Tuning" => |a| matches!(a, Action::SetPcbTool(PcbTool::Tune)),
            "Interactive Diff Pair Length Tuning" => |a| matches!(a, Action::SetPcbTool(PcbTool::DiffTune)),
            "Auto Route All..." => |a| matches!(a, Action::AutoRouteDialog),
            "Auto Route Selected" => |a| matches!(a, Action::AutoRouteSelected),
            "Route Bus..." => |a| matches!(a, Action::RouteBusDialog),
            "Fanout Selected Components" => |a| matches!(a, Action::FanoutSelected(false)),
            "BGA Escape Selected Component" => |a| matches!(a, Action::FanoutSelected(true)),
            "Gloss Selected" => |a| matches!(a, Action::GlossSelected(false)),
            "Retrace Selected" => |a| matches!(a, Action::GlossSelected(true)),
            "Clean Up Tracks" => |a| matches!(a, Action::CleanUpTracks),
            "Equalize Net Lengths" => |a| matches!(a, Action::EqualizeLengths),
            "Slice Tracks..." => |a| matches!(a, Action::SliceTracksDialog),
            "Un-Route Net" => |a| matches!(a, Action::Unroute(crate::pcb::Unroute::Net)),
            "Un-Route Component" => |a| matches!(a, Action::Unroute(crate::pcb::Unroute::Component)),
            "Un-Route Connection" => |a| matches!(a, Action::Unroute(crate::pcb::Unroute::Connection)),
            "Un-Route All" => |a| matches!(a, Action::UnrouteAllConfirm),
            "Via" => |a| matches!(a, Action::SetPcbTool(PcbTool::Via)),
            "Hole" => |a| matches!(a, Action::SetPcbTool(PcbTool::Hole)),
            "Polygon" => |a| matches!(a, Action::SetPcbTool(PcbTool::Pour)),
            "Polygon Cutout" => |a| matches!(a, Action::SetPcbTool(PcbTool::PourCutout)),
            "Keepout" => |a| matches!(a, Action::SetPcbTool(PcbTool::KeepOut)),
            "Polygon Shaped Room" => |a| matches!(a, Action::SetPcbTool(PcbTool::Room)),
            "Add Stitching to Net..." => |a| matches!(a, Action::StitchDialog),
            "Teardrops..." => |a| matches!(a, Action::TeardropsDialog),
            "Add Shielding to Net..." => |a| matches!(a, Action::ShieldDialog),
            "Stitching Groups..." => |a| matches!(a, Action::ViaGroupsList(crate::app::dlg_stitching::GroupKind::Stitching)),
            "Shielding Groups..." => |a| matches!(a, Action::ViaGroupsList(crate::app::dlg_stitching::GroupKind::Shielding)),
            "Repour All" => |a| matches!(a, Action::RepourAll),
            "Measure" => |a| matches!(a, Action::SetPcbTool(PcbTool::Measure)),
            "Measure Angle" => |a| matches!(a, Action::SetPcbTool(PcbTool::MeasureAngle)),
            "Dimension" => |a| matches!(a, Action::SetPcbTool(PcbTool::Dimension)),
            "Text" => |a| matches!(a, Action::SetPcbTool(PcbTool::Text)),
            "Note" => |a| matches!(a, Action::SetPcbTool(PcbTool::Note)),
            "Circle" => |a| matches!(a, Action::SetPcbTool(PcbTool::Shape(ShapeTool::Circle))),
            "Ellipse" => |a| matches!(a, Action::SetPcbTool(PcbTool::Shape(ShapeTool::Ellipse))),
            "Elliptical Arc" => |a| matches!(a, Action::SetPcbTool(PcbTool::Shape(ShapeTool::EllArc))),
            "Rectangle" => |a| matches!(a, Action::SetPcbTool(PcbTool::Shape(ShapeTool::Rect))),
            "Bezier" => |a| matches!(a, Action::SetPcbTool(PcbTool::Shape(ShapeTool::Bezier))),
            "Image" => |a| matches!(a, Action::SetPcbTool(PcbTool::Shape(ShapeTool::Image))),
            "Line" => |a| matches!(a, Action::SetPcbTool(PcbTool::Line)),
            "Arc" => |a| matches!(a, Action::SetPcbTool(PcbTool::Arc)),
            _ => return None,
        })
    }

    #[test]
    fn bar_groups_follow_the_reference_order_and_entries() {
        let gs = groups(None, false);
        let names: Vec<&str> = gs.iter().map(|g| g.name).collect();
        let want: Vec<&str> = REF.iter().map(|r| r.0).collect();
        assert_eq!(names, want);
        for (g, (_, entries)) in gs.iter().zip(REF) {
            let got: Vec<&str> = g.entries.iter().map(|e| e.name.as_str()).collect();
            assert_eq!(got, *entries, "entries of {}", g.name);
        }
    }

    #[test]
    fn every_entry_has_an_action_and_maps_to_it() {
        let mut seen = 0;
        for g in groups(None, false) {
            for e in &g.entries {
                let act = e.act.as_ref().unwrap_or_else(|| panic!("{} has no action", e.name));
                let check = action_check(&e.name).unwrap_or_else(|| panic!("{} has no check", e.name));
                assert!(check(&act()), "{} maps to the wrong action", e.name);
                seen += 1;
            }
        }
        // every entry of the table is checked once
        assert_eq!(seen, enabled_names().len());
    }

    #[test]
    fn separators_mark_the_groups_of_the_reference_drop_down() {
        let gs = groups(None, false);
        let routing = gs.iter().find(|g| g.name == "Routing").expect("Routing group");
        let marked: Vec<&str> = routing.entries.iter().filter(|e| e.sep_before).map(|e| e.name.as_str()).collect();
        assert_eq!(
            marked,
            [
                "Auto Route All...",
                "Fanout Selected Components",
                "Gloss Selected",
                "Un-Route Net",
                "Create xSignals From Selected Components"
            ]
        );
        assert!(gs.iter().filter(|g| g.name != "Routing").all(|g| g.entries.iter().all(|e| !e.sep_before)));
    }

    #[test]
    fn tool_in_use_marks_its_entry_and_the_tile_shows_it() {
        let gs = groups(Some(PcbTool::Route), false);
        let routing = gs.iter().find(|g| g.name == "Routing").expect("Routing group");
        assert_eq!(routing.entries.iter().position(|e| e.active), Some(0));
        // the tile shows the entry in use, whatever was used last
        assert_eq!(shown(routing.entries.iter().position(|e| e.active), 3, routing.entries.len()), 0);
        let select = gs.iter().find(|g| g.name == "Select").expect("Select group");
        assert!(select.entries.iter().all(|e| !e.active));
    }

    #[test]
    fn a_separator_is_a_flag_not_an_entry() {
        let plain = run("Find Next", CI::Ui(Icon::FindNext), || Action::FindNext);
        let marked = sep(run("Find Next", CI::Ui(Icon::FindNext), || Action::FindNext));
        assert!(!plain.sep_before && marked.sep_before);
        // the same entry index is shown with or without the separator
        let g = [plain, marked];
        assert_eq!(shown(Some(1), 0, g.len()), 1);
        assert_eq!(g.iter().filter(|e| e.sep_before).count(), 1);
    }

    #[test]
    fn tile_shows_the_entry_used_last_without_a_tool_in_use() {
        assert_eq!(shown(None, 2, 6), 2);
        assert_eq!(shown(None, 9, 6), 5, "clamped to the last entry");
        assert_eq!(shown(Some(4), 1, 6), 4, "the tool in use wins over the last used");
        assert_eq!(shown(None, 0, 0), 0, "an empty group");
    }
}
