//! The directive sections of a wire's Properties: "Classes" (the net classes the project's Parameter Sets give the
//! wire's net, each with its Parameter Set, the class values of the one picked, and a button that opens the class
//! window) and "Differential Pair" (the pair of the net when a Differential Pair directive is on it: its name, this
//! side, the partner wire or a red line naming the wires that are missing). Directives draw no names on the sheet:
//! this is where their class and pair show. The board track Properties show the same sections from the board's
//! classes and pairs (`pcb::props_track`), with the same drawing (`classes_body`, `pair_body`).

use crate::model::NetClass;
use crate::netlist::net_props::NetPair;
use crate::netlist::ObjectNet;
use crate::ui_kit::table::{text_table, ColumnDef, TextOpts};
use crate::ui_kit::{self, pal};
use eframe::egui::{self, Color32, RichText, Ui};

/// The red of a missing partner (the colour of the directive warnings).
pub const MISSING_RED: Color32 = Color32::from_rgb(0xe0, 0x50, 0x40);
/// Where the "Open Class…" button was drawn this frame (tests and screenshots find it there).
pub const OPEN_CLASS_RECT_KEY: &str = "net_dir_open_class_rect";

/// One row of the Classes table.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassLine {
    pub class: String,
    pub kind: &'static str,
    /// Where it comes from: the sheet of its Parameter Set ("A.SchDoc"), or "Board".
    pub source: String,
}

/// The rows of a wire's Classes section, from its net's Parameter Sets.
pub fn class_lines(info: &ObjectNet) -> Vec<ClassLine> {
    info.class_sources
        .iter()
        .map(|c| ClassLine {
            class: c.class.clone(),
            kind: "Net Class",
            source: c.sheet.clone(),
        })
        .collect()
}

/// The values of class `name` in `classes`, for the rows under the table (empty when there is none of that name).
pub fn class_values(classes: &[NetClass], name: &str) -> Vec<(&'static str, String)> {
    let Some(c) = classes.iter().find(|c| c.name == name) else { return vec![] };
    let mm = |v: crate::units::Nm| format!("{:.3} mm", v.mm64());
    vec![
        ("Track Width", mm(c.track_width)),
        ("Clearance", mm(c.clearance)),
        ("Via Diameter", mm(c.via_dia)),
        ("Via Hole", mm(c.via_hole)),
    ]
}

/// Asks the app to open the class window for `class` (the Open Class button, a double click on a row). The app takes it
/// after the panel is drawn (`take_class_request`) and runs `Action::OpenNetClass`.
pub fn request_class(ctx: &egui::Context, class: &str) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("net_class_open_request"), class.to_string()));
}

/// The request made by `request_class` this frame, if any.
pub fn take_class_request(ctx: &egui::Context) -> Option<String> {
    let id = egui::Id::new("net_class_open_request");
    ctx.data_mut(|d| {
        let v = d.get_temp::<String>(id);
        d.remove::<String>(id);
        v
    })
}

/// The Classes table (Class | Kind | Source), the values of the class picked (the first one until a row is clicked)
/// and the "Open Class…" button. A double click on a row or the button asks for the class window (`request_class`).
pub fn classes_body(ui: &mut Ui, id: &str, rows: &[ClassLine], classes: &[NetClass]) {
    if rows.is_empty() {
        return;
    }
    let sel_id = egui::Id::new((id, "sel"));
    let mut sel: Option<usize> = ui.ctx().data(|d| d.get_temp(sel_id)).filter(|k: &usize| *k < rows.len()).or(Some(0));
    let width = ui_kit::form_width();
    let defs = [
        ColumnDef::new("class", "Class", true, width * 0.32),
        ColumnDef::new("kind", "Kind", true, width * 0.28),
        ColumnDef::new("source", "Parameter Set", true, width * 0.40),
    ];
    let cells: Vec<Vec<String>> = rows.iter().map(|r| vec![r.class.clone(), r.kind.to_string(), r.source.clone()]).collect();
    let mut open: Option<usize> = None;
    ui_kit::in_form(ui, |ui| {
        text_table(ui, id, &defs, &cells, &mut sel, TextOpts::plain(), &mut |i, resp| {
            if resp.double_clicked() {
                open = Some(i);
            }
        });
    });
    ui.ctx().data_mut(|d| d.insert_temp(sel_id, sel.unwrap_or(0)));
    let picked = sel.and_then(|k| rows.get(k)).unwrap_or(&rows[0]);
    for (name, value) in class_values(classes, &picked.class) {
        ui_kit::prop_row(ui, name, |ui| ui.label(value));
    }
    ui_kit::prop_row(ui, "", |ui| {
        let r = ui_kit::bordered_button(ui, "Open Class\u{2026}", ui_kit::FORM_VALUE_W);
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(OPEN_CLASS_RECT_KEY), r.rect));
        if r.clicked() {
            open = rows.iter().position(|r| r.class == picked.class);
        }
    });
    if let Some(row) = open.and_then(|k| rows.get(k)) {
        request_class(ui.ctx(), &row.class);
    }
}

/// The text of the red line of a pair with no partner: the names expected ("USB_N or USB_M"), or why there are none.
pub fn missing_text(p: &NetPair) -> String {
    if p.stem.is_empty() {
        return "Not a pair name: end the net name in _P/_N, _P/_M, +/-, P/N or DP/DM".into();
    }
    let expected = match p.expected.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    };
    format!("Matching wire missing: expected {expected}")
}

/// The Differential Pair rows of the net `net`: Pair, Side, then the two sides in a table (Side | Net | Directive) when
/// the partner carries the directive too, else the red line (and the net of that name that has no directive yet).
pub fn pair_body(ui: &mut Ui, id: &str, net: &str, p: &NetPair) {
    let side = |pos: bool| if pos { "Positive" } else { "Negative" };
    ui_kit::prop_row(ui, "Pair", |ui| {
        if p.stem.is_empty() {
            ui.colored_label(pal::WEAK, "none");
        } else {
            ui.label(p.stem.as_str());
        }
    });
    if !p.stem.is_empty() {
        ui_kit::prop_row(ui, "Side", |ui| ui.label(side(p.positive)));
    }
    match &p.partner {
        Some(partner) => {
            let width = ui_kit::form_width();
            let defs = [
                ColumnDef::new("side", "Side", true, width * 0.3),
                ColumnDef::new("net", "Net", true, width * 0.4),
                ColumnDef::new("dir", "Directive", true, width * 0.3),
            ];
            let mut rows = vec![
                vec![side(p.positive).to_string(), net.to_string(), "Yes".into()],
                vec![side(!p.positive).to_string(), partner.clone(), "Yes".into()],
            ];
            if !p.positive {
                rows.swap(0, 1);
            }
            ui_kit::in_form(ui, |ui| {
                let mut sel = None;
                text_table(ui, id, &defs, &rows, &mut sel, TextOpts::plain(), &mut |_, _| {});
            });
        }
        None => {
            let text = missing_text(p);
            ui.add(egui::Label::new(RichText::new(&text).color(MISSING_RED)).wrap());
            if let Some(n) = &p.unmarked {
                ui.add(egui::Label::new(RichText::new(format!("{n} has no Differential Pair directive")).color(MISSING_RED)).wrap());
            }
        }
    }
}

/// The Classes and Differential Pair sections of a selected wire (`prefix`: "Wire" or "Wire Segment"): only those that
/// have something to show.
pub fn wire_sections(ui: &mut Ui, info: Option<&ObjectNet>, classes: &[NetClass]) {
    let Some(info) = info else { return };
    let lines = class_lines(info);
    if !lines.is_empty() && ui_kit::section_mem(ui, "Wire \u{203a} Classes", "Classes") {
        classes_body(ui, "sch_wire_classes", &lines, classes);
    }
    if let Some(p) = &info.pair {
        if ui_kit::section_mem(ui, "Wire \u{203a} Differential Pair", "Differential Pair") {
            pair_body(ui, "sch_wire_pair", &info.net, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_missing_line_names_the_expected_wires() {
        let p = NetPair {
            stem: "USB".into(),
            positive: true,
            partner: None,
            unmarked: None,
            expected: vec!["USB_N".into(), "USB_M".into()],
        };
        assert_eq!(missing_text(&p), "Matching wire missing: expected USB_N or USB_M");
        let d = NetPair {
            stem: "D".into(),
            expected: vec!["D-".into()],
            ..p.clone()
        };
        assert_eq!(missing_text(&d), "Matching wire missing: expected D-");
        assert!(missing_text(&NetPair::default()).starts_with("Not a pair name"));
    }

    #[test]
    fn class_values_are_those_of_the_named_class() {
        let list = vec![NetClass::default_class()];
        assert_eq!(class_values(&list, "Default")[0], ("Track Width", "0.250 mm".to_string()));
        assert!(class_values(&list, "Other").is_empty());
    }

    use crate::model::{Sheet, Wire};
    use crate::netlist::net_props::ClassSource;
    use eframe::egui::epaint::Shape;

    fn texts(shapes: &[eframe::egui::epaint::ClippedShape]) -> Vec<String> {
        fn walk(s: &Shape, out: &mut Vec<String>) {
            match s {
                Shape::Text(t) => out.push(t.galley.text().to_string()),
                Shape::Vec(v) => v.iter().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        shapes.iter().for_each(|c| walk(&c.shape, &mut out));
        out
    }

    /// One frame of the selected wire's Properties with `events`; returns the texts painted.
    fn frame(ctx: &egui::Context, sheet: &mut Sheet, st: &mut crate::sheet::SheetState, events: Vec<egui::Event>) -> Vec<String> {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, 1400.0));
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    crate::sheet::props_wire::wire_ui(ui, sheet, st, 0, false);
                });
            },
        );
        texts(&out.shapes)
    }

    fn press(p: egui::Pos2, down: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: down,
            modifiers: Default::default(),
        }
    }

    /// A selected wire on a net with two Parameter Sets and a Differential Pair directive (partner missing) shows the
    /// Classes section (rows, values of the class, Open Class) and the Differential Pair section with the red line; the
    /// Open Class button asks for the class window of the class picked.
    #[test]
    fn a_selected_wire_shows_its_classes_and_pair_and_the_button_asks_for_the_class() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut sheet = Sheet::default();
        sheet.wires.push(Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[0.0, 10.0], [40.0, 10.0]],
        });
        let mut fast = NetClass::default_class();
        fast.name = "Fast".into();
        fast.track_width = crate::units::Nm::from_mm(0.15);
        sheet.net_classes = vec![NetClass::default_class(), fast];
        let src = |c: &str, sh: &str| ClassSource {
            class: c.into(),
            doc: 1,
            sheet: sh.into(),
            pos: [0.0, 0.0],
        };
        sheet.object_net = Some(ObjectNet {
            net: "USB_P".into(),
            class_sources: vec![src("Fast", "A.SchDoc"), src("Power", "B.SchDoc")],
            pair: Some(NetPair {
                stem: "USB".into(),
                positive: true,
                partner: None,
                unmarked: Some("USB_N".into()),
                expected: vec!["USB_N".into(), "USB_M".into()],
            }),
            ..Default::default()
        });
        let mut st = crate::sheet::SheetState::new();
        st.sel = crate::sheet::Sel::Wire(0);
        let mut shown = vec![];
        for _ in 0..3 {
            shown = frame(&ctx, &mut sheet, &mut st, vec![]);
        }
        for want in [
            "Classes",
            "Fast",
            "Power",
            "A.SchDoc",
            "B.SchDoc",
            "0.150 mm",
            "Differential Pair",
            "USB",
            "Positive",
            "Matching wire missing: expected USB_N or USB_M",
            "USB_N has no Differential Pair directive",
        ] {
            assert!(shown.iter().any(|t| t == want), "{want} is shown: {shown:?}");
        }
        let r: egui::Rect = ctx.data(|d| d.get_temp(egui::Id::new(OPEN_CLASS_RECT_KEY))).expect("the button is drawn");
        frame(&ctx, &mut sheet, &mut st, vec![egui::Event::PointerMoved(r.center())]);
        frame(&ctx, &mut sheet, &mut st, vec![press(r.center(), true)]);
        frame(&ctx, &mut sheet, &mut st, vec![press(r.center(), false)]);
        assert_eq!(
            take_class_request(&ctx).as_deref(),
            Some("Fast"),
            "the first class is picked until a row is clicked"
        );
        assert_eq!(take_class_request(&ctx), None, "taken once");
        // A wire whose net carries no directive shows neither section.
        sheet.object_net = Some(ObjectNet {
            net: "GND".into(),
            ..Default::default()
        });
        let shown = frame(&ctx, &mut sheet, &mut st, vec![]);
        assert!(!shown.iter().any(|t| t == "Classes" || t == "Differential Pair"), "{shown:?}");
    }

    /// A made pair lists both sides with their directives.
    #[test]
    fn a_made_pair_lists_both_sides() {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut sheet = Sheet::default();
        sheet.wires.push(Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[0.0, 10.0], [40.0, 10.0]],
        });
        sheet.object_net = Some(ObjectNet {
            net: "D-".into(),
            pair: Some(NetPair {
                stem: "D".into(),
                positive: false,
                partner: Some("D+".into()),
                unmarked: None,
                expected: vec!["D+".into()],
            }),
            ..Default::default()
        });
        let mut st = crate::sheet::SheetState::new();
        st.sel = crate::sheet::Sel::Wire(0);
        let mut shown = vec![];
        for _ in 0..3 {
            shown = frame(&ctx, &mut sheet, &mut st, vec![]);
        }
        for want in ["D+", "D-", "Negative", "Positive", "Yes"] {
            assert!(shown.iter().any(|t| t == want), "{want}: {shown:?}");
        }
        assert!(!shown.iter().any(|t| t.starts_with("Matching wire missing")));
    }
}
