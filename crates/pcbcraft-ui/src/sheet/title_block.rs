//! The editor side of `sheet_geom/title_block.rs`: the items that draw or read the editor state. The rest is re-exported.

use super::View;
#[cfg(test)]
use crate::model::page;
#[cfg(test)]
use crate::model::page::PageOverrides;
#[cfg(test)]
use crate::model::{Border, Document, Project, SheetTemplate, TbAnchor};
use crate::model::{DocKind, TbAlign, TbVAlign, Workspace};
pub(crate) use crate::sheet_geom::title_block::*;
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Painter, Rect, Stroke};
#[cfg(test)]
use std::collections::BTreeMap;

/// The templates the Page Options of sheet `doc` offer and the one it draws from (`SheetState::template_choices`,
/// `template_current`): the project's template documents, then the library's items the project does not have.
pub fn sync_choices(ws: &Workspace, lib: &std::path::Path, doc: u64, st: &mut super::SheetState) {
    use crate::project::library_store::{items, StoreKind};
    st.template_choices.clear();
    st.template_current = None;
    let Some(project) = ws.projects.iter().find(|p| p.docs.iter().any(|d| d.id == doc)) else {
        return;
    };
    st.template_choices = project
        .docs
        .iter()
        .filter_map(|d| match &d.kind {
            DocKind::SheetTemplate(t) => Some(super::TemplateChoice {
                name: d.name.clone(),
                paper: t.paper.clone(),
                doc: Some(d.id),
            }),
            _ => None,
        })
        .collect();
    for item in items(lib, StoreKind::Templates) {
        if st.template_choices.iter().any(|c| c.name == item.name) {
            continue;
        }
        let paper = item.data.get("paper").and_then(|p| p.as_str()).unwrap_or("A4").to_string();
        st.template_choices.push(super::TemplateChoice {
            name: item.name,
            paper,
            doc: None,
        });
    }
    st.template_current = template_id_of(project, doc)
        .and_then(|t| project.docs.iter().find(|d| d.id == t))
        .map(|d| d.name.clone());
}

/// Sets the page state of sheet `doc` in `st` from the workspace: its block source, its page settings and the
/// project's template (what its overrides are compared with). Called before a sheet is drawn or its Properties shown.
pub fn sync_state(ws: &Workspace, doc: u64, st: &mut super::SheetState) {
    let project = ws.projects.iter().find(|p| p.docs.iter().any(|d| d.id == doc));
    st.title_block = source_for(ws, doc);
    st.page_tpl = project.map(|p| page_template(p, doc)).unwrap_or_default();
    st.tpl_base = project.map(|p| template_for(p, doc)).unwrap_or_default();
}

/// The egui anchor of a text drawn with its origin at `align` / `valign` (the 3 x 3 anchor).
pub fn text_align2(align: TbAlign, valign: TbVAlign) -> Align2 {
    match (align, valign) {
        (TbAlign::Left, TbVAlign::Top) => Align2::LEFT_TOP,
        (TbAlign::Center, TbVAlign::Top) => Align2::CENTER_TOP,
        (TbAlign::Right, TbVAlign::Top) => Align2::RIGHT_TOP,
        (TbAlign::Left, TbVAlign::Middle) => Align2::LEFT_CENTER,
        (TbAlign::Center, TbVAlign::Middle) => Align2::CENTER_CENTER,
        (TbAlign::Right, TbVAlign::Middle) => Align2::RIGHT_CENTER,
        (TbAlign::Left, TbVAlign::Bottom) => Align2::LEFT_BOTTOM,
        (TbAlign::Center, TbVAlign::Bottom) => Align2::CENTER_BOTTOM,
        (TbAlign::Right, TbVAlign::Bottom) => Align2::RIGHT_BOTTOM,
    }
}

/// The texture of picture `im`, decoded once and kept in the egui memory (the failure too, so a file the
/// build cannot read is tried once). None: the bytes are not a PNG or JPEG, or they are not base64.
pub fn texture_of(ctx: &eframe::egui::Context, im: &crate::model::TbImage) -> Option<eframe::egui::TextureHandle> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    im.data.hash(&mut h);
    let key = eframe::egui::Id::new(("tb_image_texture", h.finish()));
    if let Some(cached) = ctx.data_mut(|d| d.get_temp::<Option<eframe::egui::TextureHandle>>(key)) {
        return cached;
    }
    let tex = (|| {
        let bytes = crate::model::base64_decode(&im.data)?;
        let rgba = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let (w, hgt) = rgba.dimensions();
        let ci = eframe::egui::ColorImage::from_rgba_unmultiplied([w as usize, hgt as usize], rgba.as_raw());
        Some(ctx.load_texture(im.name.clone(), ci, eframe::egui::TextureOptions::LINEAR))
    })();
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex
}

/// The font of the block's texts at `px` pixels: the template's font ("Mono" = monospace, else proportional).
pub fn block_font(font: &str, px: f32) -> FontId {
    let family = if font.eq_ignore_ascii_case("mono") {
        eframe::egui::FontFamily::Monospace
    } else {
        eframe::egui::FontFamily::Proportional
    };
    FontId::new(px, family)
}

/// Draws the block on screen with the view of a sheet: paper-coloured box, lines, shapes and texts (lod text).
pub fn draw(p: &Painter, v: &View, src: &TbSource, inner: Inner, fill: Color32, line: Color32, ink: Color32) {
    if !src.shown {
        return;
    }
    let (min, max) = block_rect(src, inner);
    p.rect_filled(
        Rect::from_min_max(v.to_screen(pos2(min[0], min[1])), v.to_screen(pos2(max[0], max[1]))),
        0.0,
        fill,
    );
    let sw = |w: f32| Stroke::new(if w <= 0.0 { 1.0_f32 } else { (w * v.zoom).max(1.0) }, line);
    for pr in prims(src, inner) {
        match pr {
            TbPrim::Line { a, b, width } => {
                p.line_segment([v.to_screen(pos2(a[0], a[1])), v.to_screen(pos2(b[0], b[1]))], sw(width));
            }
            TbPrim::Poly { pts, closed, width } => {
                let mut s: Vec<_> = pts.iter().map(|q| v.to_screen(pos2(q[0], q[1]))).collect();
                if closed {
                    if let Some(f) = s.first().copied() {
                        s.push(f);
                    }
                }
                if s.len() >= 2 {
                    p.line(s, sw(width));
                }
            }
            TbPrim::Circle { c, r, filled, width } => {
                let at = v.to_screen(pos2(c[0], c[1]));
                if filled {
                    p.circle_filled(at, r * v.zoom, ink);
                } else {
                    p.circle_stroke(at, r * v.zoom, sw(width));
                }
            }
            TbPrim::Image { min, max, src: i } => {
                let r = Rect::from_min_max(v.to_screen(pos2(min[0], min[1])), v.to_screen(pos2(max[0], max[1])));
                match texture_of(p.ctx(), &src.tpl.images[i]) {
                    Some(t) => {
                        p.image(t.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => {
                        // The placeholder: an outlined box with the file name.
                        p.rect_stroke(r, 0.0, sw(0.0), eframe::egui::StrokeKind::Inside);
                        crate::lod::text(
                            p,
                            r.min + vec2(2.0, 2.0),
                            Align2::LEFT_TOP,
                            &src.tpl.images[i].name,
                            FontId::proportional(8.0),
                            ink,
                        );
                    }
                }
            }
            TbPrim::Text {
                pos,
                text,
                size,
                bold,
                align,
                valign,
                ..
            } => {
                let px = size * v.zoom;
                if px < 3.5 {
                    continue;
                }
                let at = v.to_screen(pos2(pos[0], pos[1]));
                let anchor = text_align2(align, valign);
                let font = block_font(&src.tpl.font, px);
                crate::lod::text_ob(p, at, anchor, &text, font.clone(), ink);
                if bold {
                    // Bold: the same text again, a fraction of a unit to the right.
                    crate::lod::text_ob(p, at + vec2(0.25 * v.zoom, 0.0), anchor, &text, font, ink);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FrameStyle, Sheet, TbArc, TbCircle, TbCurve, TbImage, TbLine, TbRect, TbText};

    fn src_with(params: &[(&str, &str)]) -> TbSource {
        let mut sheet_params = BTreeMap::new();
        for (k, v) in params {
            sheet_params.insert(k.to_string(), v.to_string());
        }
        TbSource::new(
            SheetTemplate::default(),
            sheet_params,
            TbValues {
                time: String::new(),
                title: "Power".into(),
                sheet_number: 2,
                sheet_total: 5,
                date: "13/11/2026".into(),
                project_name: "Board.PrjPcb".into(),
                version: "1.2".into(),
                variant: "[No Variations]".into(),
                project_params: BTreeMap::new(),
            },
        )
    }

    #[test]
    fn project_parameter_comes_after_the_sheet_and_before_the_template_default() {
        let mut s = src_with(&[("Owner", "sheet")]);
        s.values.project_params.insert("tcaas".into(), "trt".into());
        s.values.project_params.insert("Owner".into(), "project".into());
        s.tpl.params = vec![("Rev".into(), "A".into()), ("tcaas".into(), "tpl".into())];
        assert_eq!(resolve("=tcaas", &s), "trt", "a project parameter beats the template default");
        assert_eq!(resolve("=Owner", &s), "sheet", "the sheet's own parameter wins");
        assert_eq!(resolve("=Rev", &s), "A", "the template default still applies");
        s.values.project_params.insert("Rev".into(), String::new());
        assert_eq!(resolve("=Rev", &s), "A", "an empty project parameter does not hide the default");
    }

    #[test]
    fn specials_resolve_from_the_sheet_and_project() {
        let s = src_with(&[]);
        assert_eq!(resolve("=Title", &s), "Power");
        assert_eq!(resolve("=SheetNumber/=SheetTotal", &s), "2/5");
        assert_eq!(resolve("=Date", &s), "13/11/2026");
        assert_eq!(resolve("=ProjectName =Version =Variant", &s), "Board.PrjPcb 1.2 [No Variations]");
    }

    #[test]
    fn sheet_parameter_wins_over_template_default_and_unset_is_empty() {
        // The default template has DrawnBy "" and CompanyName "".
        let s = src_with(&[("DrawnBy", "Ann"), ("CompanyName", "*")]);
        assert_eq!(resolve("=DrawnBy", &s), "Ann");
        assert_eq!(resolve("=CompanyName", &s), "");
        assert_eq!(resolve("=NoSuchParam", &s), "");
        let mut t = src_with(&[]);
        t.tpl.params = vec![("Approved".into(), "Bob".into())];
        assert_eq!(resolve("[=Approved]", &t), "[Bob]");
        assert_eq!(resolve("a = b", &t), "a = b", "a lone = stays");
    }

    #[test]
    fn block_sits_in_the_inner_corner_on_a4_and_a3() {
        let a4 = inner_rect(paper_units("A4"), &Border::of_sheet(true, [4, 4]));
        // A4 297 x 210 mm = 1169.3 x 826.8 units; inner corner 32 units in from the paper edge.
        assert!((a4.1[0] - (297.0 / super::super::UNIT_MM - 32.0)).abs() < 1e-3);
        assert!((a4.1[1] - (210.0 / super::super::UNIT_MM - 32.0)).abs() < 1e-3);
        let a3 = inner_rect(paper_units("A3"), &Border::of_sheet(true, [4, 4]));
        assert!(a3.1[0] > a4.1[0] && a3.1[1] > a4.1[1], "A3 is bigger");
        let s = src_with(&[]);
        let (min, max) = block_rect(&s, a3);
        assert_eq!(max, a3.1, "the block's bottom-right corner is the inner corner");
        assert_eq!(max[0] - min[0], 400.0);
        assert_eq!(max[1] - min[1], 120.0);
        // The first line of the default template is the block's left edge, x = 400 from the right.
        let lines: Vec<TbPrim> = prims(&s, a3).into_iter().filter(|p| matches!(p, TbPrim::Line { .. })).collect();
        assert_eq!(
            lines[0],
            TbPrim::Line {
                a: [a3.1[0] - 400.0, a3.1[1]],
                b: [a3.1[0] - 400.0, a3.1[1] - 120.0],
                width: 0.0
            }
        );
        // The title text sits inside the block: its top-left corner is in it.
        let title = prims(&s, a3).into_iter().find_map(|p| match p {
            TbPrim::Text { pos, text, .. } if text == "Power" => Some(pos),
            _ => None,
        });
        let pos = title.expect("the =Title text is drawn");
        assert!(pos[0] > min[0] && pos[0] < max[0] && pos[1] > min[1] && pos[1] < max[1]);
    }

    #[test]
    fn the_block_sits_in_the_chosen_corner() {
        let inner: Inner = ([16.0, 16.0], [1000.0, 800.0]);
        let mut s = src_with(&[]);
        // Block point (x, y) = 10 units in from the anchor corner, for each corner.
        let cases = [
            (TbAnchor::TopLeft, [16.0 + 10.0, 16.0 + 10.0], [16.0, 16.0], [416.0, 136.0]),
            (TbAnchor::TopRight, [1000.0 - 10.0, 16.0 + 10.0], [600.0, 16.0], [1000.0, 136.0]),
            (TbAnchor::BottomLeft, [16.0 + 10.0, 800.0 - 10.0], [16.0, 680.0], [416.0, 800.0]),
            (TbAnchor::BottomRight, [1000.0 - 10.0, 800.0 - 10.0], [600.0, 680.0], [1000.0, 800.0]),
        ];
        for (anchor, point, min, max) in cases {
            s.tpl.sheet_corner = anchor;
            s.tpl.origin = Some(anchor);
            let block = block_rect(&s, inner);
            assert_eq!(page_of(anchor, block, [10.0, 10.0]), point, "{anchor:?}");
            assert_eq!(tpl_of(anchor, block, point), [10.0, 10.0], "{anchor:?} inverse");
            assert_eq!(block, (min, max), "{anchor:?} block");
            // The first line of the default block (x = 400 from its left/right edge) starts on the block's edge.
            let first = prims(&s, inner).into_iter().find_map(|p| match p {
                TbPrim::Line { a, .. } => Some(a),
                _ => None,
            });
            let a = first.expect("a line");
            assert_eq!(a[0], if anchor.left() { min[0] + 400.0 } else { max[0] - 400.0 }, "{anchor:?}");
        }
    }

    #[test]
    fn arcs_circles_curves_and_rectangles_are_primitives() {
        let mut s = src_with(&[]);
        s.tpl.lines.clear();
        s.tpl.texts.clear();
        s.tpl.arcs.push(TbArc {
            center: [10.0, 10.0],
            r: 5.0,
            start: 0.0,
            end: 90.0,
            width: 0.5,
        });
        s.tpl.circles.push(TbCircle {
            center: [20.0, 10.0],
            r: 3.0,
            filled: true,
            width: 0.0,
        });
        s.tpl.curves.push(TbCurve {
            pts: [[0.0, 0.0], [5.0, 5.0], [10.0, 5.0], [15.0, 0.0]],
            width: 0.2,
        });
        s.tpl.rects.push(TbRect {
            a: [0.0, 0.0],
            b: [30.0, 20.0],
            width: 0.0,
        });
        let inner: Inner = ([0.0, 0.0], [100.0, 100.0]);
        let all = prims(&s, inner);
        let polys = all.iter().filter(|p| matches!(p, TbPrim::Poly { .. })).count();
        assert_eq!(polys, 3, "arc, curve and rectangle");
        assert!(all.iter().any(|p| matches!(p, TbPrim::Circle { filled: true, r, .. } if *r == 3.0)));
        // The arc is mapped through the anchor: a top-left block keeps the arc's points in the block.
        s.tpl.sheet_corner = TbAnchor::TopLeft;
        s.tpl.origin = Some(TbAnchor::TopLeft);
        let arc = prims(&s, inner).into_iter().find_map(|p| match p {
            TbPrim::Poly { pts, closed: false, width, .. } if width == 0.5 => Some(pts),
            _ => None,
        });
        let pts = arc.expect("the arc");
        assert!(
            (pts[0][0] - 15.0).abs() < 1e-3 && (pts[0][1] - 10.0).abs() < 1e-3,
            "starts at (15, 10) from the top-left"
        );
    }

    #[test]
    fn a_template_frame_sets_the_border_of_the_sheet() {
        let mut t = SheetTemplate::default();
        t.frame = Some(FrameStyle::Double);
        let hidden_zones = Sheet {
            show_zones: false,
            zones_h: 4,
            zones_v: 4,
            ..Sheet::default()
        };
        let b = border_for(Some(&TbSource::new(t.clone(), BTreeMap::new(), TbValues::default())), &hidden_zones);
        assert!(
            b.draw_outer && b.draw_inner && b.zones.is_none(),
            "the template's frame wins over the sheet's fields"
        );
        let own = border_for(
            None,
            &Sheet {
                show_zones: true,
                zones_h: 6,
                zones_v: 2,
                ..Sheet::default()
            },
        );
        assert_eq!(own.zones, Some([6, 2]), "without a template the sheet's zones");
    }

    #[test]
    fn source_in_numbers_the_sheets_and_links_the_template() {
        let mut project = Project::new("P.PrjPcb".into());
        let sheet = |p: &str| {
            DocKind::Sheet(Box::new(Sheet {
                title: p.into(),
                ..Sheet::default()
            }))
        };
        project.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: sheet("a"),
        });
        project.docs.push(Document {
            id: 2,
            name: "B.SchDoc".into(),
            kind: sheet("b"),
        });
        project.docs.push(Document {
            id: 3,
            name: "T.SchTpl".into(),
            kind: DocKind::SheetTemplate(Box::default()),
        });
        assert!(source_in(&project, 2, "B.SchDoc").is_none(), "no template linked yet");
        project.sheet_template = Some(3);
        let s = source_in(&project, 2, "B.SchDoc").expect("linked");
        assert_eq!((s.values.sheet_number, s.values.sheet_total), (2, 2));
        assert_eq!(s.values.title, "B.SchDoc");
    }

    /// A project with two sheet templates: 2 (the project's, 2.54 mm U, black border) and 3 (5.08 mm U, a red
    /// border). Sheet 1 has no template of its own; sheet 4 picks template 3.
    fn two_templates() -> Project {
        let mut project = Project::new("Q.PrjPcb".into());
        let a = SheetTemplate {
            border_color: None,
            ..SheetTemplate::default()
        };
        let b = SheetTemplate {
            unit_mm: 5.08,
            border_color: Some([200, 0, 0]),
            ..SheetTemplate::default()
        };
        project.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::default()),
        });
        project.docs.push(Document {
            id: 2,
            name: "Std.SchTpl".into(),
            kind: DocKind::SheetTemplate(Box::new(a)),
        });
        project.docs.push(Document {
            id: 3,
            name: "Wide.SchTpl".into(),
            kind: DocKind::SheetTemplate(Box::new(b)),
        });
        project.docs.push(Document {
            id: 4,
            name: "B.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(Sheet {
                template: Some(3),
                ..Sheet::default()
            })),
        });
        project.sheet_template = Some(2);
        project
    }

    #[test]
    fn a_sheet_picks_its_own_template_and_the_project_template_is_the_default() {
        let mut project = two_templates();
        assert_eq!(template_id_of(&project, 1), Some(2), "no own template: the project's");
        assert_eq!(template_id_of(&project, 4), Some(3), "its own template");
        assert_eq!(source_in(&project, 4, "B.SchDoc").expect("linked").tpl.unit_mm, 5.08);
        assert_eq!(
            source_in(&project, 1, "A.SchDoc").expect("linked").tpl.unit_mm,
            SheetTemplate::default().unit_mm
        );
        // A template the project does not have (or no longer has) falls back to the project's.
        if let DocKind::Sheet(s) = &mut project.docs[3].kind {
            s.template = Some(99);
        }
        assert_eq!(template_id_of(&project, 4), Some(2));
        // No project template and no own one: the sheet has none, and its page is the built-in default.
        project.sheet_template = None;
        assert_eq!(template_id_of(&project, 1), None);
        assert!(source_in(&project, 1, "A.SchDoc").is_none());
        assert_eq!(template_for(&project, 1).unit_mm, SheetTemplate::default().unit_mm);
    }

    #[test]
    fn the_page_offers_the_project_templates_and_the_library_items_it_lacks() {
        use crate::project::library_store::{save_item, StoreItem, StoreKind};
        let dir = std::env::temp_dir().join(format!("pcbcraft-tplchoice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let item = |name: &str, t: &SheetTemplate| StoreItem {
            name: name.into(),
            description: String::new(),
            folder: String::new(),
            data: serde_json::to_value(t).unwrap(),
        };
        // The library has a wide A3 template and a copy of the project's "Std" (which the project already has).
        save_item(
            &dir,
            StoreKind::Templates,
            item(
                "Wide A3",
                &SheetTemplate {
                    paper: "A3".into(),
                    ..SheetTemplate::default()
                },
            ),
        )
        .unwrap();
        save_item(&dir, StoreKind::Templates, item("Std.SchTpl", &SheetTemplate::default())).unwrap();
        let project = two_templates();
        let mut ws = Workspace {
            name: "Test.DsnWrk".into(),
            projects: vec![project],
            next_id: 10,
            format: crate::model::WORKSPACE_FORMAT,
        };
        let mut st = crate::sheet::SheetState::new();
        sync_choices(&ws, &dir, 4, &mut st);
        let names: Vec<&str> = st.template_choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names.iter().filter(|n| **n == "Std.SchTpl").count(),
            1,
            "the project's template is listed once: {names:?}"
        );
        let wide = st.template_choices.iter().find(|c| c.name == "Wide A3").expect("the library item is offered");
        assert_eq!(
            (wide.paper.as_str(), wide.doc),
            ("A3", None),
            "a library item the project lacks has no document yet"
        );
        let wide_doc = st
            .template_choices
            .iter()
            .find(|c| c.name == "Wide.SchTpl")
            .expect("the project's template is offered");
        assert_eq!(wide_doc.doc, Some(3));
        assert_eq!(st.template_current.as_deref(), Some("Wide.SchTpl"), "sheet 4 uses its own template");
        sync_choices(&ws, &dir, 1, &mut st);
        assert_eq!(st.template_current.as_deref(), Some("Std.SchTpl"), "sheet 1 uses the project's template");
        ws.projects[0].sheet_template = None;
        sync_choices(&ws, &dir, 1, &mut st);
        assert_eq!(st.template_current, None, "no template in use: the built-in block");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sheet_at(project: &Project, i: usize) -> &Sheet {
        match &project.docs[i].kind {
            DocKind::Sheet(s) => s,
            _ => panic!("document {i} is not a sheet"),
        }
    }

    #[test]
    fn the_sheet_border_colour_is_the_override_else_the_template_else_black() {
        let mut project = two_templates();
        let black = crate::model::page::DEFAULT_BORDER;
        // The project's template has no colour: black.
        let s1 = source_in(&project, 1, "A.SchDoc").expect("linked");
        assert_eq!(border_rgb(Some(&s1), sheet_at(&project, 0)), black);
        // Template 3 has a red border; sheet 4 follows it.
        let s4 = source_in(&project, 4, "B.SchDoc").expect("linked");
        assert_eq!(border_rgb(Some(&s4), sheet_at(&project, 3)), [200, 0, 0]);
        // A sheet override wins over the template's colour.
        if let DocKind::Sheet(s) = &mut project.docs[3].kind {
            s.page.border_color = Some([0, 0, 255]);
        }
        let s4 = source_in(&project, 4, "B.SchDoc").expect("linked");
        assert_eq!(border_rgb(Some(&s4), sheet_at(&project, 3)), [0, 0, 255]);
        // Without a template the sheet's own override is used, else black.
        let plain = Sheet::default();
        assert_eq!(border_rgb(None, &plain), black);
        let mut over = Sheet::default();
        over.page.border_color = Some([9, 9, 9]);
        assert_eq!(border_rgb(None, &over), [9, 9, 9]);
    }

    #[test]
    fn a_sheet_overrides_its_template_and_can_hide_its_block() {
        let mut project = Project::new("P.PrjPcb".into());
        project.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::default()),
        });
        project.docs.push(Document {
            id: 2,
            name: "T.SchTpl".into(),
            kind: DocKind::SheetTemplate(Box::default()),
        });
        project.sheet_template = Some(2);
        let inner: Inner = ([0.0, 0.0], [500.0, 500.0]);
        let s = source_in(&project, 1, "A.SchDoc").expect("linked");
        assert_eq!(s.tpl.unit_mm, SheetTemplate::default().unit_mm, "no override: the template's U");
        assert!(!prims(&s, inner).is_empty(), "the block is drawn");
        // The sheet overrides its U and hides its block.
        if let DocKind::Sheet(sh) = &mut project.docs[0].kind {
            sh.page.unit_mm = Some(5.08);
            sh.page.show_title_block = Some(false);
        }
        let hidden = source_in(&project, 1, "A.SchDoc").expect("still linked");
        assert_eq!(hidden.tpl.unit_mm, 5.08);
        assert!(!hidden.shown && prims(&hidden, inner).is_empty(), "nothing of the block is drawn or printed");
        let frame = |b: &Border| (b.draw_outer, b.draw_inner, b.zones);
        assert_eq!(frame(&hidden.border), frame(&s.border), "the frame stays (only its scale follows the U)");
        assert_eq!(page_template(&project, 1).unit_mm, 5.08);
        assert_eq!(
            template_for(&project, 1).unit_mm,
            SheetTemplate::default().unit_mm,
            "the project's template is not changed"
        );
    }

    #[test]
    fn a_block_text_takes_both_equals_and_bracket_names() {
        let mut s = src_with(&[("DrawnBy", "Ann")]);
        s.values.project_params.insert("Customer".into(), "ACME".into());
        assert_eq!(resolve("=DrawnBy", &s), "Ann", "the old form still works");
        assert_eq!(resolve("[DrawnBy] for [Customer]", &s), "Ann for ACME", "[Name] works in the block");
        assert_eq!(resolve("[title] [SheetNumber] of [SheetTotal]", &s), "Power 2 of 5", "specials, no case");
        assert_eq!(resolve("[Nobody] =Nobody.", &s), "[Nobody] .", "unknown brackets stay, unknown = is empty");
        assert_eq!(resolve("[[Customer]", &s), "[Customer]", "[[ is a literal bracket");
    }

    #[test]
    fn a_text_box_follows_its_alignment() {
        let mut s = src_with(&[]);
        s.tpl.lines.clear();
        s.tpl.texts = vec![TbText {
            x: 50.0,
            y: 10.0,
            text: "ABCD".into(),
            size: 10.0,
            bold: false,
            align: TbAlign::Center,
            valign: Default::default(),
        }];
        let inner: Inner = ([0.0, 0.0], [200.0, 200.0]);
        let b = text_box(&s, inner, 0).expect("box");
        let mid = (b[0] + b[2]) / 2.0;
        assert!((mid - (200.0 - 50.0)).abs() < 1e-3, "centred on its point");
        let _ = TbLine {
            a: [0.0, 0.0],
            b: [1.0, 1.0],
            width: 0.0,
        };
    }

    #[test]
    fn the_origin_corner_places_the_elements_in_the_block() {
        // A text at (10, 10) from the top-left origin of a block in the bottom-right corner of the sheet.
        let inner: Inner = ([16.0, 16.0], [1000.0, 800.0]);
        let mut s = src_with(&[]);
        s.tpl.lines.clear();
        s.tpl.texts = vec![TbText {
            x: 10.0,
            y: 10.0,
            text: "X".into(),
            size: 6.0,
            bold: false,
            align: TbAlign::Left,
            valign: TbVAlign::Top,
        }];
        s.tpl.sheet_corner = TbAnchor::BottomRight;
        s.tpl.origin = Some(TbAnchor::TopLeft);
        let at = |s: &TbSource| {
            prims(s, inner).into_iter().find_map(|p| match p {
                TbPrim::Text { pos, .. } => Some(pos),
                _ => None,
            })
        };
        let (min, max) = block_rect(&s, inner);
        assert_eq!(at(&s), Some([min[0] + 10.0, min[1] + 10.0]), "from the block's top-left");
        s.tpl.origin = Some(TbAnchor::BottomRight);
        assert_eq!(at(&s), Some([max[0] - 10.0, max[1] - 10.0]), "from the block's bottom-right");
        assert_eq!(block_rect(&s, inner).1, inner.1, "the block stays in its sheet corner");
    }

    #[test]
    fn moving_the_origin_keeps_every_element_on_the_sheet() {
        let inner: Inner = ([16.0, 16.0], [1000.0, 800.0]);
        let mut s = src_with(&[]);
        s.tpl.lines.clear();
        s.tpl.arcs.push(TbArc {
            center: [30.0, 20.0],
            r: 12.0,
            start: 10.0,
            end: 100.0,
            width: 0.0,
        });
        s.tpl.rects.push(TbRect {
            a: [5.0, 5.0],
            b: [60.0, 30.0],
            width: 0.0,
        });
        s.tpl.images.push(TbImage {
            x: 100.0,
            y: 10.0,
            w: 40.0,
            h: 20.0,
            keep_aspect: false,
            px: [0, 0],
            name: String::new(),
            data: String::new(),
        });
        s.tpl.texts = vec![TbText {
            x: 200.0,
            y: 30.0,
            text: "T".into(),
            size: 6.0,
            bold: false,
            align: TbAlign::Left,
            valign: TbVAlign::Top,
        }];
        s.tpl.origin = Some(TbAnchor::TopLeft);
        let before = prims(&s, inner);
        for to in TbAnchor::ALL {
            let mut t = s.clone();
            t.tpl.set_origin(to);
            assert_eq!(t.tpl.origin(), to);
            let after = prims(&t, inner);
            assert_eq!(after.len(), before.len());
            for (a, b) in before.iter().zip(after.iter()) {
                match (a, b) {
                    (TbPrim::Poly { pts: pa, closed: ca, .. }, TbPrim::Poly { pts: pb, closed: cb, .. }) => {
                        assert_eq!(ca, cb);
                        // Every point stays on the sheet (the arc may now run the other way round).
                        for q in pa {
                            assert!(
                                pb.iter().any(|r| (r[0] - q[0]).abs() < 1e-3 && (r[1] - q[1]).abs() < 1e-3),
                                "{to:?}: {q:?} moved"
                            );
                        }
                    }
                    (TbPrim::Text { pos: pa, .. }, TbPrim::Text { pos: pb, .. }) => {
                        assert!((pa[0] - pb[0]).abs() < 1e-3 && (pa[1] - pb[1]).abs() < 1e-3, "{to:?}: text moved");
                    }
                    (TbPrim::Image { min: a0, max: a1, .. }, TbPrim::Image { min: b0, max: b1, .. }) => {
                        assert!(a0 == b0 && a1 == b1, "{to:?}: picture moved");
                    }
                    (TbPrim::Line { a: la, b: lb, .. }, TbPrim::Line { a: ma, b: mb, .. }) => {
                        assert_eq!((la, lb), (ma, mb));
                    }
                    other => panic!("kinds differ: {other:?}"),
                }
            }
        }
    }

    #[test]
    fn zone_marks_show_with_zones_and_not_with_simple() {
        let paper = [1169.0, 827.0];
        let mut t = SheetTemplate::default();
        t.frame = Some(FrameStyle::Zones);
        t.zones_h = 4;
        t.zones_v = 3;
        let zones = zone_marks(&t.border(), paper).expect("zones drawn");
        assert!(
            zones.labels.iter().any(|(_, s)| s == "1") && zones.labels.iter().any(|(_, s)| s == "4"),
            "numbers along the top and bottom"
        );
        assert!(
            zones.labels.iter().any(|(_, s)| s == "A") && zones.labels.iter().any(|(_, s)| s == "C"),
            "letters down the sides"
        );
        assert!(!zones.lines.is_empty(), "dividing lines between zones");
        t.frame = Some(FrameStyle::Simple);
        assert!(zone_marks(&t.border(), paper).is_none(), "a Simple frame has no zone marks");
    }

    #[test]
    fn a_template_with_only_an_anchor_reads_its_block_as_before() {
        // A format 14 template: `anchor` sets both the sheet corner and the origin.
        let t: SheetTemplate = serde_json::from_str(r#"{"anchor":"TopLeft","size":[400.0,120.0]}"#).expect("reads");
        assert_eq!(t.sheet_corner, TbAnchor::TopLeft);
        assert_eq!(t.origin(), TbAnchor::TopLeft);
        let inner: Inner = ([16.0, 16.0], [1000.0, 800.0]);
        let s = TbSource::new(t, BTreeMap::new(), TbValues::default());
        assert_eq!(block_rect(&s, inner).0, [16.0, 16.0], "the block still sits top left");
        let split: SheetTemplate = serde_json::from_str(r#"{"sheet_corner":"BottomRight","origin":"TopLeft"}"#).expect("reads");
        assert_eq!((split.sheet_corner, split.origin()), (TbAnchor::BottomRight, TbAnchor::TopLeft));
    }
}

#[cfg(test)]
mod unit_tests {
    //! Schematic U: the conversions, the paper that keeps its size, the grid origin and the
    //! shown coordinates.
    use super::*;
    use crate::model::{sub_mm, tpl_scale, DocKind, Document, FrameStyle, GridOrigin, Project, Sheet, Wire, DEFAULT_UNIT_MM, SUB_PER_U};
    use crate::sheet::{fmt_units, paper_rect, shown_of, sub_of_shown, SheetState, UNIT_MM};
    use eframe::egui::{pos2, vec2};

    fn sheet_a4() -> Sheet {
        Sheet {
            paper: "A4".into(),
            ..Sheet::default()
        }
    }

    #[test]
    fn u_is_ten_sheet_units_and_the_default_template_scale_is_one() {
        assert_eq!(SUB_PER_U, 10.0, "one U is ten sheet units");
        assert_eq!(tpl_scale(DEFAULT_UNIT_MM), 1.0, "100 mil: the scale of every schematic before");
        assert_eq!(tpl_scale(5.08), 0.5);
        assert!((sub_mm(2.54) - 0.254).abs() < 1e-9);
        assert!((sub_mm(5.08) - 0.508).abs() < 1e-6);
    }

    #[test]
    fn the_paper_keeps_its_size_on_paper_while_the_content_grows() {
        let s = sheet_a4();
        let at_default = paper_rect(&s, 1.0);
        assert!((at_default.width() - 297.0 / UNIT_MM).abs() < 1e-2, "default: as before");
        let big = paper_rect(&s, tpl_scale(5.08));
        // Fewer sheet units across the same 297 mm: the content of a 5.08 mm U is twice as big on paper.
        assert!((big.width() * sub_mm(5.08) - 297.0).abs() < 1e-2);
        assert!((big.width() * 2.0 - at_default.width()).abs() < 1e-2);
    }

    #[test]
    fn the_block_and_its_frame_keep_their_size_on_paper() {
        let at_default = TbSource::of_template(SheetTemplate::default(), BTreeMap::new(), TbValues::default());
        let mut big_tpl = SheetTemplate::default();
        big_tpl.unit_mm = 5.08;
        let big = TbSource::of_template(big_tpl, BTreeMap::new(), TbValues::default());
        assert_eq!(at_default.k, 1.0);
        assert_eq!(big.k, 0.5);
        let mm = |s: &TbSource| (s.border.outer * sub_mm(s.tpl.unit_mm), s.border.inner * sub_mm(s.tpl.unit_mm));
        let (a, b) = (mm(&at_default), mm(&big));
        assert!((a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4, "frame in mm: {a:?} vs {b:?}");
        let width_mm = |s: &TbSource| s.tpl.size[0] * sub_mm(s.tpl.unit_mm);
        assert!((width_mm(&at_default) - width_mm(&big)).abs() < 1e-3, "block width in mm");
        // The template itself is not changed: the scaled copy is made per sheet.
        assert_eq!(big.tpl.unit_mm, 5.08);
    }

    #[test]
    fn the_grid_passes_through_the_grid_origin_and_snap_follows_it() {
        let s = Sheet {
            grid: 10.0,
            snap: true,
            ..sheet_a4()
        };
        let mut st = SheetState::new();
        assert_eq!(st.grid_origin(&s), pos2(0.0, 0.0), "no template: the paper's corner, as before");
        let mut t = SheetTemplate::default();
        t.grid_origin = GridOrigin::Center;
        st.title_block = Some(TbSource::of_template(t, BTreeMap::new(), TbValues::default()));
        let paper = paper_rect(&s, st.k());
        let o = st.grid_origin(&s);
        assert!(
            (o.x - paper.width() / 2.0).abs() < 1e-3 && (o.y - paper.height() / 2.0).abs() < 1e-3,
            "centre: {o:?}"
        );
        // Lines at o + n * grid: a point 4 right and 6 down of the centre snaps to the line 10 below it.
        assert_eq!(crate::sheet::snap_to(o + vec2(4.0, 6.0), 10.0, o), o + vec2(0.0, 10.0));
        assert_eq!(crate::sheet::snap_to(o + vec2(-4.0, -4.0), 10.0, o), o);
    }

    #[test]
    fn grid_lines_stay_on_the_paper_and_pass_through_the_origin() {
        use crate::sheet::title_block::grid_lines;
        use eframe::egui::{pos2, vec2, Rect};
        let [w, h] = paper_units("A4");
        let paper = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
        let on = |v: f32, a: f32| (v - a).abs() < 1e-3;
        let step = 10.0;
        let (xs, ys) = grid_lines(paper, pos2(w / 2.0, h / 2.0), step, paper);
        // Every line is inside the paper, and the lines through the centre are on the centre's grid.
        assert!(xs.iter().all(|&x| x >= 0.0 && x <= w) && ys.iter().all(|&y| y >= 0.0 && y <= h));
        assert!(
            xs.iter().any(|&x| on(x, w / 2.0)) && ys.iter().any(|&y| on(y, h / 2.0)),
            "the centre is a grid point"
        );
        let on_grid = |v: f32, o: f32| {
            let n = (v - o) / step;
            (n - n.round()).abs() < 1e-3
        };
        assert!(
            xs.iter().all(|&x| on_grid(x, w / 2.0)) && ys.iter().all(|&y| on_grid(y, h / 2.0)),
            "every line is n * step from the centre"
        );
        assert!(xs.windows(2).all(|p| on(p[1] - p[0], step)), "even pitch");
        // Corners: a grid from the top-left corner starts at 0; from the bottom-right corner it ends on the edge.
        let (xs, ys) = grid_lines(paper, pos2(0.0, 0.0), step, paper);
        assert!(on(xs[0], 0.0) && on(ys[0], 0.0));
        let (xs, ys) = grid_lines(paper, pos2(w, h), step, paper);
        assert!(on(*xs.last().unwrap(), w) && on(*ys.last().unwrap(), h));
        assert!(
            on(xs[0], w - ((w / step).floor() * step)),
            "the first line is the last one counted back from the edge"
        );
        // The pitch follows the U: 2.54 mm (100 mil) gives 10 template units of 0.254 mm, 5.08 mm gives 20, and
        // 0.1 in is the same as 2.54 mm.
        let pitch = |unit_mm: f32| {
            let (xs, _) = grid_lines(paper, pos2(0.0, 0.0), unit_mm / crate::model::TPL_SUB_MM, paper);
            xs[1] - xs[0]
        };
        assert!(on(pitch(2.54), 10.0));
        assert!(on(pitch(5.08), 20.0));
        assert!(on(pitch(25.4 / 10.0), 10.0), "0.1 in");
        // A line is never drawn outside the area either, and an empty area or a zero step gives nothing.
        let area = Rect::from_min_max(pos2(100.0, 100.0), pos2(120.0, 120.0));
        let (xs, ys) = grid_lines(paper, pos2(0.0, 0.0), step, area);
        assert_eq!((xs.len(), ys.len()), (3, 3));
        assert_eq!(grid_lines(paper, pos2(0.0, 0.0), 0.0, paper), (vec![], vec![]));
        assert_eq!(
            grid_lines(paper, pos2(0.0, 0.0), step, Rect::from_min_max(pos2(-50.0, -50.0), pos2(-10.0, -10.0))),
            (vec![], vec![])
        );
    }

    #[test]
    fn every_grid_origin_point_is_on_the_paper() {
        let paper = [1169.0_f32, 827.0];
        let pts: Vec<[f32; 2]> = GridOrigin::ALL.iter().map(|g| g.point(paper)).collect();
        assert_eq!(pts[0], [0.0, 0.0]);
        assert_eq!(pts[4], [584.5, 413.5]);
        assert_eq!(pts[8], paper);
        assert!(pts.iter().all(|p| p[0] >= 0.0 && p[0] <= paper[0] && p[1] >= 0.0 && p[1] <= paper[1]));
    }

    #[test]
    fn coordinates_show_in_mm_or_inches_and_convert_back() {
        // Shown in inches (false) and millimetres (true); U is never shown.
        assert_eq!(fmt_units(10.0, false, 2.54), "0.1 in");
        assert_eq!(fmt_units(25.0, false, 2.54), "0.25 in");
        assert_eq!(fmt_units(0.0, false, 2.54), "0 in");
        assert_eq!(fmt_units(10.0, true, 2.54), "2.54 mm");
        assert_eq!(fmt_units(10.0, true, 5.08), "5.08 mm", "a sheet of a larger U has larger sheet units");
        assert_eq!(fmt_units(100.0, true, 5.08), "50.8 mm");
        let shown = shown_of(37.0, false, 5.08);
        assert!((sub_of_shown(shown, false, 5.08) - 37.0).abs() < 1e-4);
        assert!((sub_of_shown(shown_of(37.0, true, 5.08), true, 5.08) - 37.0).abs() < 1e-3);
    }

    #[test]
    fn the_template_keeps_its_unit_and_grid_origin_and_old_files_read_the_defaults() {
        let mut t = SheetTemplate::default();
        t.unit_mm = 5.08;
        t.grid_origin = GridOrigin::BottomCenter;
        let back: SheetTemplate = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back.unit_mm, 5.08);
        assert_eq!(back.grid_origin, GridOrigin::BottomCenter);
        let mut v = serde_json::to_value(SheetTemplate::default()).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("unit_mm");
        obj.remove("grid_origin");
        let old: SheetTemplate = serde_json::from_value(v).unwrap();
        assert_eq!(old.unit_mm, 2.54);
        assert_eq!(old.grid_origin, GridOrigin::TopLeft);
    }

    #[test]
    fn the_netlist_does_not_change_with_the_unit() {
        let project = |unit: f32| {
            let mut p = Project::new("P.PrjPcb".into());
            let mut s = sheet_a4();
            s.wires.push(Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[0.0, 0.0], [100.0, 0.0]],
            });
            s.labels.push(crate::model::NetLabel {
                locked: false,
                rot: 0,
                pos: [0.0, 0.0],
                text: "N1".into(),
                style: None,
            });
            p.docs.push(Document {
                id: 1,
                name: "A.SchDoc".into(),
                kind: DocKind::Sheet(Box::new(s)),
            });
            let tpl = SheetTemplate {
                unit_mm: unit,
                ..SheetTemplate::default()
            };
            p.docs.push(Document {
                id: 2,
                name: "T.SchTpl".into(),
                kind: DocKind::SheetTemplate(Box::new(tpl)),
            });
            p.sheet_template = Some(2);
            p
        };
        let lib = crate::library::Library::open(std::env::temp_dir().join("pcbcraft-unit-tests-unused"), false);
        let (a, b) = (crate::netlist::extract(&project(2.54), &lib), crate::netlist::extract(&project(5.08), &lib));
        assert_eq!(format!("{:?}", a.nets), format!("{:?}", b.nets));
        assert!(a.nets.iter().any(|n| format!("{n:?}").contains("N1")), "the net is found");
    }

    #[test]
    fn the_built_in_block_defaults_come_from_the_sheet_and_the_default_template() {
        let base = builtin_base(false, [3, 2]);
        assert_eq!(base.frame_style(), FrameStyle::Simple, "the frame follows Show Zones");
        assert_eq!((base.zones_h, base.zones_v), (3, 2), "the zones are the sheet's own");
        assert_eq!(base.grid_origin, GridOrigin::TopLeft, "the grid starts at the top-left corner, as before");
        assert_eq!(base.sheet_corner, TbAnchor::BottomRight, "the block is bottom right, as before");
        assert_eq!(base.margin, None);
        assert!(page::show_title_block(&PageOverrides::default()), "the block is shown");
        // No frame or margin override: the sheet's own border, exactly as before.
        assert_eq!(builtin_border(false, [3, 2], &PageOverrides::default()), Border::of_sheet(false, [3, 2]));
        assert_eq!(builtin_border(true, [4, 4], &PageOverrides::default()), Border::of_sheet(true, [4, 4]));
        // Grid, corner and visibility overrides leave the frame alone.
        let moved = PageOverrides {
            sheet_corner: Some(TbAnchor::TopLeft),
            grid_origin: Some(GridOrigin::Center),
            show_title_block: Some(false),
            ..PageOverrides::default()
        };
        assert_eq!(builtin_border(true, [4, 4], &moved), Border::of_sheet(true, [4, 4]));
        // A frame override is applied on the built-in base.
        let simple = PageOverrides {
            frame: Some(FrameStyle::Simple),
            ..PageOverrides::default()
        };
        let b = builtin_border(true, [4, 4], &simple);
        assert!(b.draw_outer && !b.draw_inner && b.zones.is_none(), "a Simple frame draws one line");
        // The built-in block: 400 x 150 units in the corner, flush with the inner rectangle.
        let inner: Inner = ([16.0, 16.0], [800.0, 560.0]);
        assert_eq!(builtin_block_rect(TbAnchor::BottomRight, inner), ([400.0, 410.0], [800.0, 560.0]));
        assert_eq!(builtin_block_rect(TbAnchor::TopLeft, inner), ([16.0, 16.0], [416.0, 166.0]));
    }

    #[test]
    fn a_grid_origin_override_moves_the_grid_of_a_sheet_without_a_template() {
        let mut project = Project::new("P.PrjPcb".into());
        let page = PageOverrides {
            grid_origin: Some(GridOrigin::BottomRight),
            ..PageOverrides::default()
        };
        project.docs.push(Document {
            id: 1,
            name: "A.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(Sheet { page, ..Sheet::default() })),
        });
        assert!(project.sheet_template.is_none(), "no template in the project");
        let sheet = match &project.docs[0].kind {
            DocKind::Sheet(s) => (**s).clone(),
            _ => unreachable!("the document is a sheet"),
        };
        let mut st = SheetState::new();
        st.page_tpl = page_template(&project, 1);
        let paper = paper_rect(&sheet, st.k());
        let o = st.grid_origin(&sheet);
        assert!(
            (o.x - paper.width()).abs() < 1e-3 && (o.y - paper.height()).abs() < 1e-3,
            "the override: bottom right, {o:?}"
        );
        // Without the override the grid starts at the paper's top-left corner.
        let plain = Sheet::default();
        st.page_tpl = page_template(&Project::new("Q.PrjPcb".into()), 1);
        assert_eq!(st.grid_origin(&plain), pos2(0.0, 0.0), "no override: the paper's corner");
    }
}
