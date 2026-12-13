//! Several elements of the sheet template editor (`view_template`): the selection as a list (its last element
//! is the primary), the rubber band that selects the elements inside a box, the group move, the delete and the
//! values the selected elements share. Pure functions over the template, so the tests run without a window.

use super::canvas::{geo_of, remove, translate, Geo, Sel};
use crate::model::{SheetTemplate, TbAlign, TbArc, TbCircle, TbCurve, TbImage, TbLine, TbRect, TbText, TbVAlign};
use crate::sheet::title_block::{self as tb, Inner, TbSource};

/// The kinds of element, singular and plural, in the order the summary lists them.
const KINDS: [(&str, &str); 7] = [
    ("text", "texts"),
    ("line", "lines"),
    ("arc", "arcs"),
    ("circle", "circles"),
    ("curve", "curves"),
    ("rectangle", "rectangles"),
    ("picture", "pictures"),
];

/// A number property of an element: the stroke thickness, a radius, the angles of an arc, a text's height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Num {
    Width,
    Radius,
    StartAngle,
    EndAngle,
    Height,
}

/// A yes-or-no property of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Flag {
    Filled,
    Bold,
    KeepAspect,
}

/// What the selected elements share of one property.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shared<T> {
    /// Some element has no such property (or nothing is selected): no row.
    Missing,
    /// Every element has it, with this value.
    Same(T),
    /// Every element has it, with different values: the first element's value is shown, marked as mixed.
    Mixed(T),
}

/// The inner rectangle of the sheet's frame for template `t` (the same as the canvas uses).
pub(super) fn inner_of(t: &SheetTemplate) -> Inner {
    tb::inner_rect(tb::paper_units(&t.paper), &t.border())
}

/// Index of an element in its kind's list.
fn index_of(s: Sel) -> usize {
    match s {
        Sel::Line(i) | Sel::Arc(i) | Sel::Curve(i) | Sel::Rect(i) | Sel::Circle(i) | Sel::Text(i) | Sel::Image(i) => i,
    }
}

/// The position of an element's kind in `KINDS`.
fn kind_index(s: Sel) -> usize {
    match s {
        Sel::Text(_) => 0,
        Sel::Line(_) => 1,
        Sel::Arc(_) => 2,
        Sel::Circle(_) => 3,
        Sel::Curve(_) => 4,
        Sel::Rect(_) => 5,
        Sel::Image(_) => 6,
    }
}

/// Every element of the template, texts first.
pub(super) fn all_sels(t: &SheetTemplate) -> Vec<Sel> {
    let mut v: Vec<Sel> = Vec::new();
    v.extend((0..t.texts.len()).map(Sel::Text));
    v.extend((0..t.lines.len()).map(Sel::Line));
    v.extend((0..t.arcs.len()).map(Sel::Arc));
    v.extend((0..t.circles.len()).map(Sel::Circle));
    v.extend((0..t.curves.len()).map(Sel::Curve));
    v.extend((0..t.rects.len()).map(Sel::Rect));
    v.extend((0..t.images.len()).map(Sel::Image));
    v
}

/// Shift+click: adds `s` to the selection, or takes it out when it is there.
pub(super) fn toggle(sels: &mut Vec<Sel>, s: Sel) {
    match sels.iter().position(|x| *x == s) {
        Some(i) => {
            sels.remove(i);
        }
        None => sels.push(s),
    }
}

/// Adds the elements of `more` that are not selected yet (the order of `sels` stays, the new ones go last).
pub(super) fn add_all(sels: &mut Vec<Sel>, more: &[Sel]) {
    for s in more {
        if !sels.contains(s) {
            sels.push(*s);
        }
    }
}

/// The bounding box (min corner, max corner) of an element's geometry, in template coordinates.
pub(super) fn bounds(src: &TbSource, inner: Inner, s: Sel) -> Option<([f32; 2], [f32; 2])> {
    match geo_of(src, inner, s)? {
        Geo::Pts(pts, _) => {
            let mut it = pts.into_iter();
            let first = it.next()?;
            Some(it.fold((first, first), |(lo, hi), p| {
                ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])])
            }))
        }
        Geo::Ring(c, r, _) => Some(([c[0] - r, c[1] - r], [c[0] + r, c[1] + r])),
        Geo::Boxed(a, b) => Some(([a[0].min(b[0]), a[1].min(b[1])], [a[0].max(b[0]), a[1].max(b[1])])),
    }
}

/// The bounding box of all of `sels` together (None when there is none).
pub(super) fn bbox_of(src: &TbSource, inner: Inner, sels: &[Sel]) -> Option<([f32; 2], [f32; 2])> {
    sels.iter()
        .filter_map(|s| bounds(src, inner, *s))
        .reduce(|(a, b), (c, d)| ([a[0].min(c[0]), a[1].min(c[1])], [b[0].max(d[0]), b[1].max(d[1])]))
}

/// The rubber band from corner `a` to corner `b` (template coordinates, any order): the elements whose whole
/// box lies inside it. Elements that only touch the band are left out.
pub(super) fn rubber_select(src: &TbSource, inner: Inner, a: [f32; 2], b: [f32; 2]) -> Vec<Sel> {
    let lo = [a[0].min(b[0]), a[1].min(b[1])];
    let hi = [a[0].max(b[0]), a[1].max(b[1])];
    all_sels(&src.tpl)
        .into_iter()
        .filter(|s| bounds(src, inner, *s).is_some_and(|(p, q)| p[0] >= lo[0] && p[1] >= lo[1] && q[0] <= hi[0] && q[1] <= hi[1]))
        .collect()
}

/// Moves every element of `sels` by `d` template units. Only those elements move.
pub(super) fn translate_all(t: &mut SheetTemplate, sels: &[Sel], d: [f32; 2]) {
    for s in sels {
        translate(t, *s, d);
    }
}

/// Removes every element of `sels`. Within one kind the higher indices go first, so the others keep their place.
pub(super) fn remove_all(t: &mut SheetTemplate, sels: &[Sel]) {
    let mut order = sels.to_vec();
    order.sort_by_key(|s| std::cmp::Reverse(index_of(*s)));
    for s in order {
        remove(t, s);
    }
}

/// The elements copied or cut from a template (Edit > Copy, Cut, Paste): a copy of each element, and the top-left
/// corner `at` of their box (template units). A paste puts that corner where the pointer is.
#[derive(Clone, Default)]
pub(super) struct TplClip {
    pub texts: Vec<TbText>,
    pub lines: Vec<TbLine>,
    pub arcs: Vec<TbArc>,
    pub circles: Vec<TbCircle>,
    pub curves: Vec<TbCurve>,
    pub rects: Vec<TbRect>,
    pub images: Vec<TbImage>,
    pub at: [f32; 2],
}

impl TplClip {
    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
            && self.lines.is_empty()
            && self.arcs.is_empty()
            && self.circles.is_empty()
            && self.curves.is_empty()
            && self.rects.is_empty()
            && self.images.is_empty()
    }
}

/// Copies the elements `sels` of `t`; `at` is the top-left corner of their box (see `bbox_of`).
pub(super) fn copy_of(t: &SheetTemplate, sels: &[Sel], at: [f32; 2]) -> TplClip {
    let mut clip = TplClip { at, ..TplClip::default() };
    for s in sels {
        let i = index_of(*s);
        match s {
            Sel::Text(_) => clip.texts.extend(t.texts.get(i).cloned()),
            Sel::Line(_) => clip.lines.extend(t.lines.get(i).cloned()),
            Sel::Arc(_) => clip.arcs.extend(t.arcs.get(i).cloned()),
            Sel::Circle(_) => clip.circles.extend(t.circles.get(i).cloned()),
            Sel::Curve(_) => clip.curves.extend(t.curves.get(i).cloned()),
            Sel::Rect(_) => clip.rects.extend(t.rects.get(i).cloned()),
            Sel::Image(_) => clip.images.extend(t.images.get(i).cloned()),
        }
    }
    clip
}

/// Pastes `clip` into `t` with its corner `at` moved to `to` (the copies are new elements, at the end of their
/// kinds' lists). Returns the new elements' selection, the primary one last.
pub(super) fn paste_clip(t: &mut SheetTemplate, clip: &TplClip, to: [f32; 2]) -> Vec<Sel> {
    let d = [to[0] - clip.at[0], to[1] - clip.at[1]];
    let mut out = vec![];
    for x in &clip.texts {
        t.texts.push(x.clone());
        out.push(Sel::Text(t.texts.len() - 1));
    }
    for x in &clip.lines {
        t.lines.push(x.clone());
        out.push(Sel::Line(t.lines.len() - 1));
    }
    for x in &clip.arcs {
        t.arcs.push(x.clone());
        out.push(Sel::Arc(t.arcs.len() - 1));
    }
    for x in &clip.circles {
        t.circles.push(x.clone());
        out.push(Sel::Circle(t.circles.len() - 1));
    }
    for x in &clip.curves {
        t.curves.push(x.clone());
        out.push(Sel::Curve(t.curves.len() - 1));
    }
    for x in &clip.rects {
        t.rects.push(x.clone());
        out.push(Sel::Rect(t.rects.len() - 1));
    }
    for x in &clip.images {
        t.images.push(x.clone());
        out.push(Sel::Image(t.images.len() - 1));
    }
    translate_all(t, &out, d);
    out
}

/// The summary of a selection: "3 texts", or "5 elements: 3 texts, 2 lines" when the kinds differ.
pub(super) fn summary(sels: &[Sel]) -> String {
    let mut counts = [0usize; 7];
    for s in sels {
        counts[kind_index(*s)] += 1;
    }
    let parts: Vec<String> = KINDS
        .iter()
        .zip(counts)
        .filter(|(_, n)| *n > 0)
        .map(|((one, many), n)| format!("{n} {}", if n == 1 { one } else { many }))
        .collect();
    match parts.len() {
        0 => "Nothing selected".to_string(),
        1 => parts[0].clone(),
        _ => format!("{} elements: {}", sels.len(), parts.join(", ")),
    }
}

/// The value of a property over `sels`: `Same` when every element has it with one value, `Mixed` when they
/// differ, `Missing` when one has no such property.
pub(super) fn shared_by<T: Copy + PartialEq>(sels: &[Sel], get: impl Fn(Sel) -> Option<T>) -> Shared<T> {
    let vals: Option<Vec<T>> = sels.iter().map(|s| get(*s)).collect();
    match vals.as_deref() {
        None | Some([]) => Shared::Missing,
        Some(v) if v.iter().all(|x| *x == v[0]) => Shared::Same(v[0]),
        Some(v) => Shared::Mixed(v[0]),
    }
}

/// The number property `n` of element `s`, when the element has it.
pub(super) fn num_of(t: &SheetTemplate, s: Sel, n: Num) -> Option<f32> {
    use Num::*;
    match (s, n) {
        (Sel::Line(i), Width) => t.lines.get(i).map(|x| x.width),
        (Sel::Arc(i), Width) => t.arcs.get(i).map(|x| x.width),
        (Sel::Curve(i), Width) => t.curves.get(i).map(|x| x.width),
        (Sel::Rect(i), Width) => t.rects.get(i).map(|x| x.width),
        (Sel::Circle(i), Width) => t.circles.get(i).map(|x| x.width),
        (Sel::Arc(i), Radius) => t.arcs.get(i).map(|x| x.r),
        (Sel::Circle(i), Radius) => t.circles.get(i).map(|x| x.r),
        (Sel::Arc(i), StartAngle) => t.arcs.get(i).map(|x| x.start),
        (Sel::Arc(i), EndAngle) => t.arcs.get(i).map(|x| x.end),
        (Sel::Text(i), Height) => t.texts.get(i).map(|x| x.size),
        _ => None,
    }
}

/// Writes number property `n` of element `s`. False when the element has no such property.
pub(super) fn set_num(t: &mut SheetTemplate, s: Sel, n: Num, v: f32) -> bool {
    use Num::*;
    let slot: Option<&mut f32> = match (s, n) {
        (Sel::Line(i), Width) => t.lines.get_mut(i).map(|x| &mut x.width),
        (Sel::Arc(i), Width) => t.arcs.get_mut(i).map(|x| &mut x.width),
        (Sel::Curve(i), Width) => t.curves.get_mut(i).map(|x| &mut x.width),
        (Sel::Rect(i), Width) => t.rects.get_mut(i).map(|x| &mut x.width),
        (Sel::Circle(i), Width) => t.circles.get_mut(i).map(|x| &mut x.width),
        (Sel::Arc(i), Radius) => t.arcs.get_mut(i).map(|x| &mut x.r),
        (Sel::Circle(i), Radius) => t.circles.get_mut(i).map(|x| &mut x.r),
        (Sel::Arc(i), StartAngle) => t.arcs.get_mut(i).map(|x| &mut x.start),
        (Sel::Arc(i), EndAngle) => t.arcs.get_mut(i).map(|x| &mut x.end),
        (Sel::Text(i), Height) => t.texts.get_mut(i).map(|x| &mut x.size),
        _ => None,
    };
    match slot {
        Some(x) => {
            *x = v;
            true
        }
        None => false,
    }
}

/// The yes-or-no property `f` of element `s`, when the element has it.
pub(super) fn flag_of(t: &SheetTemplate, s: Sel, f: Flag) -> Option<bool> {
    match (s, f) {
        (Sel::Circle(i), Flag::Filled) => t.circles.get(i).map(|x| x.filled),
        (Sel::Text(i), Flag::Bold) => t.texts.get(i).map(|x| x.bold),
        (Sel::Image(i), Flag::KeepAspect) => t.images.get(i).map(|x| x.keep_aspect),
        _ => None,
    }
}

/// Writes yes-or-no property `f` of element `s`. False when the element has no such property.
pub(super) fn set_flag(t: &mut SheetTemplate, s: Sel, f: Flag, v: bool) -> bool {
    let slot: Option<&mut bool> = match (s, f) {
        (Sel::Circle(i), Flag::Filled) => t.circles.get_mut(i).map(|x| &mut x.filled),
        (Sel::Text(i), Flag::Bold) => t.texts.get_mut(i).map(|x| &mut x.bold),
        (Sel::Image(i), Flag::KeepAspect) => t.images.get_mut(i).map(|x| &mut x.keep_aspect),
        _ => None,
    };
    match slot {
        Some(x) => {
            *x = v;
            true
        }
        None => false,
    }
}

/// The text anchor (horizontal, vertical) of element `s`, when it is a text.
pub(super) fn anchor_of(t: &SheetTemplate, s: Sel) -> Option<(TbAlign, TbVAlign)> {
    match s {
        Sel::Text(i) => t.texts.get(i).map(|x| (x.align, x.valign)),
        _ => None,
    }
}

/// Writes the text anchor of element `s`. False when it is not a text.
pub(super) fn set_anchor(t: &mut SheetTemplate, s: Sel, a: TbAlign, v: TbVAlign) -> bool {
    match s {
        Sel::Text(i) => match t.texts.get_mut(i) {
            Some(x) => {
                x.align = a;
                x.valign = v;
                true
            }
            None => false,
        },
        _ => false,
    }
}

/// Writes number property `n` to every element of `sels` that has it.
pub(super) fn set_num_all(t: &mut SheetTemplate, sels: &[Sel], n: Num, v: f32) {
    for s in sels {
        set_num(t, *s, n, v);
    }
}

/// Writes yes-or-no property `f` to every element of `sels` that has it.
pub(super) fn set_flag_all(t: &mut SheetTemplate, sels: &[Sel], f: Flag, v: bool) {
    for s in sels {
        set_flag(t, *s, f, v);
    }
}

/// Writes the text anchor to every text of `sels`.
pub(super) fn set_anchor_all(t: &mut SheetTemplate, sels: &[Sel], a: TbAlign, v: TbVAlign) {
    for s in sels {
        set_anchor(t, *s, a, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{TbArc, TbCircle, TbImage, TbLine, TbRect, TbText, TbVAlign};
    use crate::sheet::title_block::TbValues;
    use std::collections::BTreeMap;

    fn src(t: SheetTemplate) -> TbSource {
        TbSource::new(t, BTreeMap::new(), TbValues::default())
    }

    fn inner() -> Inner {
        ([16.0, 16.0], [1000.0, 800.0])
    }

    fn line(a: [f32; 2], b: [f32; 2], width: f32) -> TbLine {
        TbLine { a, b, width }
    }

    /// Three lines in a row: boxes [10,20], [40,50] and [70,80] on x, all at y 10..10.
    fn three_lines() -> SheetTemplate {
        SheetTemplate {
            lines: vec![
                line([10.0, 10.0], [20.0, 10.0], 0.5),
                line([40.0, 10.0], [50.0, 10.0], 0.5),
                line([70.0, 10.0], [80.0, 10.0], 1.0),
            ],
            texts: vec![],
            ..SheetTemplate::default()
        }
    }

    #[test]
    fn a_rubber_band_selects_the_elements_wholly_inside_it() {
        let s = src(three_lines());
        // Dragged from the far corner back: the order of the corners does not matter.
        let got = rubber_select(&s, inner(), [55.0, 20.0], [5.0, 0.0]);
        assert_eq!(got, vec![Sel::Line(0), Sel::Line(1)], "the third line is outside the band");
        // A band that only crosses the middle of a line selects nothing: the whole box must be inside.
        assert!(rubber_select(&s, inner(), [42.0, 0.0], [46.0, 20.0]).is_empty());
    }

    #[test]
    fn shift_adds_to_the_selection_and_a_second_shift_takes_out() {
        let mut sels = vec![Sel::Line(0)];
        add_all(&mut sels, &[Sel::Line(0), Sel::Line(2)]);
        assert_eq!(sels, vec![Sel::Line(0), Sel::Line(2)], "no repeats");
        toggle(&mut sels, Sel::Line(0));
        assert_eq!(sels, vec![Sel::Line(2)], "a selected element is taken out");
        toggle(&mut sels, Sel::Line(1));
        assert_eq!(sels, vec![Sel::Line(2), Sel::Line(1)], "the newest is the primary (last)");
    }

    #[test]
    fn a_group_move_moves_all_and_only_the_selected() {
        let mut t = three_lines();
        translate_all(&mut t, &[Sel::Line(0), Sel::Line(2)], [5.0, -5.0]);
        assert_eq!(t.lines[0].a, [15.0, 5.0]);
        assert_eq!(t.lines[0].b, [25.0, 5.0]);
        assert_eq!(t.lines[2].a, [75.0, 5.0]);
        assert_eq!(t.lines[1].a, [40.0, 10.0], "the unselected line stays");
    }

    #[test]
    fn the_group_box_covers_all_selected() {
        let s = src(three_lines());
        assert_eq!(bbox_of(&s, inner(), &[Sel::Line(0), Sel::Line(2)]), Some(([10.0, 10.0], [80.0, 10.0])));
        assert_eq!(bbox_of(&s, inner(), &[]), None);
    }

    #[test]
    fn delete_removes_all_selected_and_keeps_the_rest_in_place() {
        let mut t = three_lines();
        t.circles.push(TbCircle {
            center: [0.0, 0.0],
            r: 1.0,
            filled: false,
            width: 0.0,
        });
        // Removing line 0 and line 2 (and the circle) must not shift the wrong element.
        remove_all(&mut t, &[Sel::Line(0), Sel::Line(2), Sel::Circle(0)]);
        assert_eq!(t.lines.len(), 1);
        assert_eq!(t.lines[0].a, [40.0, 10.0], "line 1 is the one left");
        assert!(t.circles.is_empty());
    }

    #[test]
    fn the_summary_names_the_kinds() {
        assert_eq!(
            summary(&[Sel::Text(0), Sel::Text(1), Sel::Text(2), Sel::Line(0), Sel::Line(1)]),
            "5 elements: 3 texts, 2 lines"
        );
        assert_eq!(summary(&[Sel::Text(0)]), "1 text");
        assert_eq!(summary(&[Sel::Circle(0), Sel::Circle(1)]), "2 circles");
        assert_eq!(summary(&[]), "Nothing selected");
    }

    #[test]
    fn a_shared_value_shows_when_all_are_equal_and_mixed_otherwise() {
        let t = three_lines();
        let sels = [Sel::Line(0), Sel::Line(1)];
        assert_eq!(shared_by(&sels, |s| num_of(&t, s, Num::Width)), Shared::Same(0.5));
        let sels = [Sel::Line(0), Sel::Line(2)];
        assert_eq!(shared_by(&sels, |s| num_of(&t, s, Num::Width)), Shared::Mixed(0.5));
        // A text has no thickness: the row does not show for a mix with a line.
        let sels = [Sel::Line(0), Sel::Text(0)];
        assert_eq!(shared_by(&sels, |s| num_of(&t, s, Num::Width)), Shared::Missing);
        assert_eq!(shared_by(&[], |s| num_of(&t, s, Num::Width)), Shared::<f32>::Missing);
    }

    #[test]
    fn a_multi_edit_sets_the_field_on_every_selected_element() {
        let mut t = three_lines();
        set_num_all(&mut t, &[Sel::Line(0), Sel::Line(2)], Num::Width, 2.0);
        assert_eq!((t.lines[0].width, t.lines[1].width, t.lines[2].width), (2.0, 0.5, 2.0));
        t.circles.push(TbCircle {
            center: [0.0, 0.0],
            r: 1.0,
            filled: false,
            width: 0.0,
        });
        t.circles.push(TbCircle {
            center: [5.0, 0.0],
            r: 2.0,
            filled: false,
            width: 0.0,
        });
        set_flag_all(&mut t, &[Sel::Circle(0), Sel::Circle(1)], Flag::Filled, true);
        assert!(t.circles.iter().all(|c| c.filled));
        t.texts.push(TbText {
            x: 0.0,
            y: 0.0,
            text: "a".into(),
            size: 6.0,
            bold: false,
            align: TbAlign::Left,
            valign: TbVAlign::Top,
        });
        t.texts.push(TbText {
            x: 0.0,
            y: 0.0,
            text: "b".into(),
            size: 9.0,
            bold: false,
            align: TbAlign::Left,
            valign: TbVAlign::Top,
        });
        let texts = [Sel::Text(0), Sel::Text(1)];
        set_num_all(&mut t, &texts, Num::Height, 4.0);
        set_flag_all(&mut t, &texts, Flag::Bold, true);
        set_anchor_all(&mut t, &texts, TbAlign::Right, TbVAlign::Middle);
        for x in &t.texts {
            assert_eq!((x.size, x.bold, x.align, x.valign), (4.0, true, TbAlign::Right, TbVAlign::Middle));
        }
        // An element without the property is left alone.
        assert!(!set_num(&mut t, Sel::Line(0), Num::Height, 1.0));
    }

    #[test]
    fn an_arc_and_a_circle_share_their_radius_row_but_not_the_arc_angles() {
        let mut t = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        t.arcs.push(TbArc {
            center: [0.0, 0.0],
            r: 10.0,
            start: 0.0,
            end: 90.0,
            width: 0.5,
        });
        t.circles.push(TbCircle {
            center: [0.0, 0.0],
            r: 10.0,
            filled: false,
            width: 0.5,
        });
        let both = [Sel::Arc(0), Sel::Circle(0)];
        assert_eq!(shared_by(&both, |s| num_of(&t, s, Num::Radius)), Shared::Same(10.0));
        assert_eq!(shared_by(&both, |s| num_of(&t, s, Num::StartAngle)), Shared::Missing);
        assert_eq!(
            shared_by(&both, |s| num_of(&t, s, Num::Width)),
            Shared::Same(0.5),
            "thickness is common to both"
        );
    }

    #[test]
    fn a_picture_has_no_thickness_and_only_keep_aspect_is_shared() {
        let mut t = SheetTemplate {
            lines: vec![],
            texts: vec![],
            ..SheetTemplate::default()
        };
        t.images.push(TbImage {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
            keep_aspect: true,
            px: [1, 1],
            name: String::new(),
            data: String::new(),
        });
        t.rects.push(TbRect {
            a: [0.0, 0.0],
            b: [1.0, 1.0],
            width: 0.0,
        });
        let both = [Sel::Image(0), Sel::Rect(0)];
        assert_eq!(shared_by(&both, |s| num_of(&t, s, Num::Width)), Shared::Missing);
        assert_eq!(shared_by(&[Sel::Image(0)], |s| flag_of(&t, s, Flag::KeepAspect)), Shared::Same(true));
    }
}

#[cfg(test)]
mod clip_tests {
    use super::*;
    use crate::model::TbLine;

    fn line(a: [f32; 2], b: [f32; 2]) -> TbLine {
        TbLine { a, b, width: 0.0 }
    }

    #[test]
    fn a_pasted_element_lands_at_the_place_given_and_is_selected() {
        let mut t = SheetTemplate {
            lines: vec![line([10.0, 10.0], [20.0, 10.0]), line([50.0, 50.0], [60.0, 50.0])],
            ..SheetTemplate::default()
        };
        let clip = copy_of(&t, &[Sel::Line(0)], [10.0, 10.0]);
        assert!(!clip.is_empty());
        let sels = paste_clip(&mut t, &clip, [30.0, 40.0]);
        assert_eq!(sels, vec![Sel::Line(2)], "the copy is the new element, and it is selected");
        assert_eq!(t.lines.len(), 3);
        assert_eq!(t.lines[2].a, [30.0, 40.0], "the copy's corner went to the place given");
        assert_eq!(t.lines[2].b, [40.0, 40.0]);
        assert_eq!(t.lines[0].a, [10.0, 10.0], "the original stays where it was");
    }

    #[test]
    fn a_cut_of_several_elements_pastes_them_all_together() {
        let mut t = SheetTemplate {
            lines: vec![line([0.0, 0.0], [1.0, 0.0]), line([0.0, 5.0], [1.0, 5.0]), line([9.0, 9.0], [10.0, 9.0])],
            ..SheetTemplate::default()
        };
        let sels = vec![Sel::Line(0), Sel::Line(1)];
        let clip = copy_of(&t, &sels, [0.0, 0.0]);
        remove_all(&mut t, &sels);
        assert_eq!(t.lines.len(), 1);
        let pasted = paste_clip(&mut t, &clip, [100.0, 100.0]);
        assert_eq!(pasted.len(), 2, "both come back");
        assert_eq!(t.lines.len(), 3);
        assert_eq!(t.lines[1].a, [100.0, 100.0]);
        assert_eq!(t.lines[2].a, [100.0, 105.0], "they keep their relative place");
    }
}
