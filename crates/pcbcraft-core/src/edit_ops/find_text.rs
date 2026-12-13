//! Find Text and Replace Text for the schematic and the board (Edit menu, Ctrl+F, Ctrl+H, F3).
//!
//! The core works on the documents only (no UI): `sheet_hits` / `pcb_hits` list every text that matches
//! the query in the chosen scopes, in document order; `step` moves through them with wrap-around;
//! `sheet_replace` / `pcb_replace` return a changed copy of the document (one hit, or all of them) so the
//! caller pushes one undo step. A designator replacement is refused when it would make two parts (or
//! footprints) share a designator.

use crate::model::{Pcb, Sheet};

/// What the search looks in. All on by default; the board has no parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    /// Part designators (schematic) and footprint designators (board).
    pub designators: bool,
    /// Part comments / values (schematic) and footprint comments (board).
    pub comments: bool,
    /// Net labels (schematic) and net names (board).
    pub net_labels: bool,
    /// Free texts: schematic texts; board texts and dimension texts.
    pub free_texts: bool,
    /// Notes: schematic notes and board notes.
    pub notes: bool,
    /// Parameter values of the parts (schematic only).
    pub params: bool,
}

impl Default for Scope {
    fn default() -> Self {
        Scope {
            designators: true,
            comments: true,
            net_labels: true,
            free_texts: true,
            notes: true,
            params: true,
        }
    }
}

/// The text searched for and how it matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub match_case: bool,
    pub whole_word: bool,
    pub scope: Scope,
}

impl Default for Query {
    fn default() -> Self {
        Query::new("")
    }
}

impl Query {
    pub fn new(text: &str) -> Self {
        Query {
            text: text.to_string(),
            match_case: false,
            whole_word: false,
            scope: Scope::default(),
        }
    }
}

/// The field of an object a hit is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Designator,
    Comment,
    NetLabel,
    FreeText,
    /// Text of a board dimension.
    DimText,
    Note,
    /// Value of the parameter with this index in `Part::params`.
    Param(usize),
}

/// One match: the field of the object `index` (part, label, text, note, footprint, net, ...) and a point to
/// centre the view on (sheet units on a schematic, board millimetres on the board).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub field: Field,
    pub index: usize,
    pub pos: [f32; 2],
}

fn fold(c: char, match_case: bool) -> char {
    if match_case {
        c
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Character ranges `[start, end)` of the matches of the query in `hay`, left to right, not overlapping.
fn spans(hay: &str, q: &Query) -> Vec<(usize, usize)> {
    if q.text.is_empty() {
        return vec![];
    }
    let orig: Vec<char> = hay.chars().collect();
    let h: Vec<char> = orig.iter().map(|c| fold(*c, q.match_case)).collect();
    let needle: Vec<char> = q.text.chars().map(|c| fold(c, q.match_case)).collect();
    let n = needle.len();
    let mut out = vec![];
    let mut i = 0;
    while i + n <= h.len() {
        let whole = !q.whole_word || ((i == 0 || !is_word(orig[i - 1])) && (i + n == orig.len() || !is_word(orig[i + n])));
        if whole && h[i..i + n] == needle[..] {
            out.push((i, i + n));
            i += n;
        } else {
            i += 1;
        }
    }
    out
}

/// Whether `hay` contains a match of the query.
pub fn matches(hay: &str, q: &Query) -> bool {
    !spans(hay, q).is_empty()
}

/// `hay` with every match of the query replaced by `with` (`hay` unchanged when there is none).
pub fn replace_in(hay: &str, q: &Query, with: &str) -> String {
    let sp = spans(hay, q);
    if sp.is_empty() {
        return hay.to_string();
    }
    let chars: Vec<char> = hay.chars().collect();
    let mut out = String::with_capacity(hay.len());
    let mut at = 0;
    for (s, e) in sp {
        out.extend(chars[at..s].iter());
        out.push_str(with);
        at = e;
    }
    out.extend(chars[at..].iter());
    out
}

/// Every match in the schematic `sheet`, in document order: parts (designator, comment, parameters), net
/// labels, texts, notes. Empty for an empty query.
pub fn sheet_hits(sheet: &Sheet, q: &Query) -> Vec<Hit> {
    let mut out = vec![];
    if q.text.is_empty() {
        return out;
    }
    for (i, p) in sheet.parts.iter().enumerate() {
        if q.scope.designators && matches(&p.designator, q) {
            out.push(Hit {
                field: Field::Designator,
                index: i,
                pos: p.pos,
            });
        }
        if q.scope.comments && matches(&p.value, q) {
            out.push(Hit {
                field: Field::Comment,
                index: i,
                pos: p.pos,
            });
        }
        if q.scope.params {
            for (k, (_, v)) in p.params.iter().enumerate() {
                if matches(v, q) {
                    out.push(Hit {
                        field: Field::Param(k),
                        index: i,
                        pos: p.pos,
                    });
                }
            }
        }
    }
    if q.scope.net_labels {
        for (i, l) in sheet.labels.iter().enumerate() {
            if matches(&l.text, q) {
                out.push(Hit {
                    field: Field::NetLabel,
                    index: i,
                    pos: l.pos,
                });
            }
        }
    }
    if q.scope.free_texts {
        for (i, t) in sheet.texts.iter().enumerate() {
            if matches(&t.text, q) {
                out.push(Hit {
                    field: Field::FreeText,
                    index: i,
                    pos: t.pos,
                });
            }
        }
    }
    if q.scope.notes {
        for (i, n) in sheet.notes.iter().enumerate() {
            if matches(&n.text, q) {
                out.push(Hit {
                    field: Field::Note,
                    index: i,
                    pos: n.min,
                });
            }
        }
    }
    out
}

/// Every match on the board `pcb`, in document order: footprints (designator, comment), net names, texts,
/// dimension texts, board notes.
pub fn pcb_hits(pcb: &Pcb, q: &Query) -> Vec<Hit> {
    let mut out = vec![];
    if q.text.is_empty() {
        return out;
    }
    let mm = |p: [crate::units::Nm; 2]| [p[0].mm(), p[1].mm()];
    for (i, f) in pcb.footprints.iter().enumerate() {
        let pos = mm(f.pos);
        if q.scope.designators && matches(&f.designator, q) {
            out.push(Hit {
                field: Field::Designator,
                index: i,
                pos,
            });
        }
        if q.scope.comments && matches(&f.comment, q) {
            out.push(Hit {
                field: Field::Comment,
                index: i,
                pos,
            });
        }
    }
    if q.scope.net_labels {
        for (i, n) in pcb.nets.iter().enumerate() {
            if matches(&n.name, q) {
                out.push(Hit {
                    field: Field::NetLabel,
                    index: i,
                    pos: net_point(pcb, n.id.0).unwrap_or([0.0, 0.0]),
                });
            }
        }
    }
    if q.scope.free_texts {
        for (i, t) in pcb.texts.iter().enumerate() {
            if matches(&t.text, q) {
                out.push(Hit {
                    field: Field::FreeText,
                    index: i,
                    pos: mm(t.pos),
                });
            }
        }
        for (i, d) in pcb.dimensions.iter().enumerate() {
            if d.text.as_deref().is_some_and(|s| matches(s, q)) {
                out.push(Hit {
                    field: Field::DimText,
                    index: i,
                    pos: mm(d.a),
                });
            }
        }
    }
    if q.scope.notes {
        for (i, n) in pcb.notes.iter().enumerate() {
            if matches(&n.text, q) {
                out.push(Hit {
                    field: Field::Note,
                    index: i,
                    pos: mm(n.min),
                });
            }
        }
    }
    out
}

/// A point on the net `id`: its first track point, else its first via, else one of its pads.
fn net_point(pcb: &Pcb, id: u32) -> Option<[f32; 2]> {
    let on = |n: crate::model::NetId| n.0 == id;
    if let Some(t) = pcb.tracks.iter().find(|t| on(t.net)) {
        return t.points.first().map(|p| [p[0].mm(), p[1].mm()]);
    }
    if let Some(v) = pcb.vias.iter().find(|v| on(v.net)) {
        return Some([v.pos[0].mm(), v.pos[1].mm()]);
    }
    for f in &pcb.footprints {
        if let Some((num, _)) = f.pad_nets.iter().find(|(_, n)| on(*n)) {
            if let Some(d) = pcb.fp_defs.get(&f.footprint) {
                if let Some(pad) = d.pads.iter().find(|p| &p.number == num) {
                    let (fx, fy) = (f.pos[0].mm(), f.pos[1].mm());
                    return Some([fx + pad.pos[0].mm(), fy + pad.pos[1].mm()]);
                }
            }
            return Some([f.pos[0].mm(), f.pos[1].mm()]);
        }
    }
    None
}

/// The hit after (`forward`) or before the current one in `hits`, wrapping around. The current hit is the
/// one with the same field and index; without it, the first (forward) or the last (back). None when there
/// are no hits.
pub fn step(hits: &[Hit], cur: Option<Hit>, forward: bool) -> Option<usize> {
    let n = hits.len();
    if n == 0 {
        return None;
    }
    let at = cur.and_then(|c| hits.iter().position(|h| h.field == c.field && h.index == c.index));
    Some(match at {
        Some(i) if forward => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None if forward => 0,
        None => n - 1,
    })
}

/// Whether the parts `a` and `b` are parts of one multi-part component (they share their designator).
fn same_component(a: &crate::model::Part, b: &crate::model::Part) -> bool {
    a.group != 0 && a.group == b.group
}

/// Replaces the matches of the query in the schematic: in the hit `only` when given, else in every hit.
/// Returns the changed copy and the number of fields changed (0 leaves nothing to undo; the caller
/// keeps its sheet). A designator is refused, with a message, when the new one is already used by another
/// part of the sheet or by one of `reserved` (the designators of the other sheets of the project).
pub fn sheet_replace(sheet: &Sheet, q: &Query, with: &str, only: Option<&Hit>, reserved: &[String]) -> Result<(Sheet, usize), String> {
    let hits = match only {
        Some(h) => vec![*h],
        None => sheet_hits(sheet, q),
    };
    let mut ns = sheet.clone();
    let mut n = 0;
    for h in &hits {
        match h.field {
            Field::Designator => {
                let i = h.index;
                let group = ns.parts[i].group;
                let targets: Vec<usize> = if group != 0 {
                    (0..ns.parts.len()).filter(|j| ns.parts[*j].group == group).collect()
                } else {
                    vec![i]
                };
                for j in targets {
                    let p = &mut ns.parts[j];
                    if matches(&p.designator, q) {
                        p.designator = replace_in(&p.designator, q, with);
                        n += 1;
                    }
                }
            }
            Field::Comment => {
                let p = &mut ns.parts[h.index];
                p.value = replace_in(&p.value, q, with);
                n += 1;
            }
            Field::Param(k) => {
                let p = &mut ns.parts[h.index];
                if let Some((_, v)) = p.params.get_mut(k) {
                    *v = replace_in(v, q, with);
                    n += 1;
                }
            }
            Field::NetLabel => {
                let l = &mut ns.labels[h.index];
                l.text = replace_in(&l.text, q, with);
                n += 1;
            }
            Field::FreeText => {
                let t = &mut ns.texts[h.index];
                t.text = replace_in(&t.text, q, with);
                n += 1;
            }
            Field::Note => {
                let t = &mut ns.notes[h.index];
                t.text = replace_in(&t.text, q, with);
                n += 1;
            }
            Field::DimText => {}
        }
    }
    if n == 0 {
        return Ok((sheet.clone(), 0));
    }
    for (i, p) in ns.parts.iter().enumerate() {
        if p.designator == sheet.parts[i].designator {
            continue;
        }
        if reserved.iter().any(|r| r == &p.designator) {
            return Err(format!("Designator {} is already used on another sheet of the project", p.designator));
        }
        if ns
            .parts
            .iter()
            .enumerate()
            .any(|(j, o)| j != i && o.designator == p.designator && !same_component(p, o))
        {
            return Err(format!("Designator {} is already used by another part", p.designator));
        }
    }
    Ok((ns, n))
}

/// Replaces the matches of the query on the board: in the hit `only` when given, else in every hit. Returns
/// the changed copy and the number of fields changed. A footprint designator, or a net name, is refused when
/// another footprint (or net) already has it.
pub fn pcb_replace(pcb: &Pcb, q: &Query, with: &str, only: Option<&Hit>) -> Result<(Pcb, usize), String> {
    let hits = match only {
        Some(h) => vec![*h],
        None => pcb_hits(pcb, q),
    };
    let mut np = pcb.clone();
    let mut n = 0;
    for h in &hits {
        let i = h.index;
        match h.field {
            Field::Designator => {
                let f = &mut np.footprints[i];
                f.designator = replace_in(&f.designator, q, with);
            }
            Field::Comment => {
                let f = &mut np.footprints[i];
                f.comment = replace_in(&f.comment, q, with);
            }
            Field::NetLabel => {
                let nm = &mut np.nets[i];
                nm.name = replace_in(&nm.name, q, with);
            }
            Field::FreeText => {
                let t = &mut np.texts[i];
                t.text = replace_in(&t.text, q, with);
            }
            Field::DimText => {
                if let Some(t) = np.dimensions[i].text.as_mut() {
                    *t = replace_in(t, q, with);
                }
            }
            Field::Note => {
                let t = &mut np.notes[i];
                t.text = replace_in(&t.text, q, with);
            }
            Field::Param(_) => {}
        }
        n += 1;
    }
    if n == 0 {
        return Ok((pcb.clone(), 0));
    }
    for (i, f) in np.footprints.iter().enumerate() {
        if f.designator == pcb.footprints[i].designator {
            continue;
        }
        if np.footprints.iter().enumerate().any(|(j, o)| j != i && o.designator == f.designator) {
            return Err(format!("Designator {} is already used by another footprint", f.designator));
        }
    }
    for (i, nm) in np.nets.iter().enumerate() {
        if nm.name == pcb.nets[i].name {
            continue;
        }
        if np.nets.iter().enumerate().any(|(j, o)| j != i && o.name == nm.name) {
            return Err(format!("Net name {} is already used", nm.name));
        }
    }
    Ok((np, n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Part, SchNote, SchText};

    fn part(des: &str, value: &str) -> Part {
        Part {
            designator: des.into(),
            value: value.into(),
            ..Default::default()
        }
    }

    fn sheet() -> Sheet {
        let mut s = Sheet::default();
        s.parts.push(part("R1", "10k"));
        s.parts.push(part("R2", "4k7 resistor"));
        s.parts.push(part("C1", "100n"));
        s.labels.push(crate::model::NetLabel {
            locked: false,
            rot: 0,
            pos: [1.0, 2.0],
            text: "VCC_3V3".into(),
            style: None,
        });
        s.texts.push(SchText {
            locked: false,
            pos: [3.0, 4.0],
            text: "power rail note".into(),
            size: 8.0,
            rot: 0,
            style: None,
        });
        s.notes.push(SchNote {
            locked: false,
            collapsed: false,
            fill: None,
            border: None,
            min: [5.0, 6.0],
            max: [9.0, 9.0],
            text: "check the VCC".into(),
            style: None,
        });
        s.parts[1].params.push(("Tolerance".into(), "1%".into()));
        s
    }

    #[test]
    fn case_folding_follows_match_case() {
        let s = sheet();
        let mut q = Query::new("r1");
        assert_eq!(sheet_hits(&s, &q).len(), 1, "case-insensitive by default");
        q.match_case = true;
        assert!(sheet_hits(&s, &q).is_empty(), "r1 does not match R1 with match case");
        q.text = "R1".into();
        assert_eq!(sheet_hits(&s, &q).len(), 1);
    }

    #[test]
    fn whole_word_needs_word_edges() {
        let s = sheet();
        let mut q = Query::new("k");
        q.scope = Scope {
            designators: false,
            comments: true,
            net_labels: false,
            free_texts: false,
            notes: false,
            params: false,
        };
        // "4k7" contains "k" inside a word, "10k" too
        assert_eq!(sheet_hits(&s, &q).len(), 2);
        q.whole_word = true;
        assert!(sheet_hits(&s, &q).is_empty(), "k is never a whole word here");
        let mut v = Query::new("100n");
        v.whole_word = true;
        assert_eq!(sheet_hits(&s, &v).len(), 1, "100n is a whole value");
        let mut vcc = Query::new("VCC");
        vcc.whole_word = true;
        // "VCC_3V3" is one word: only the note "check the VCC" matches
        let hits = sheet_hits(&s, &vcc);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].field, Field::Note);
    }

    #[test]
    fn scopes_limit_the_hits() {
        let s = sheet();
        let mut q = Query::new("VCC");
        q.scope = Scope {
            net_labels: false,
            ..Scope::default()
        };
        let fields: Vec<Field> = sheet_hits(&s, &q).iter().map(|h| h.field).collect();
        assert_eq!(fields, vec![Field::Note], "the label is out of scope");
        q.scope = Scope {
            designators: true,
            comments: false,
            net_labels: false,
            free_texts: false,
            notes: false,
            params: false,
        };
        assert!(sheet_hits(&s, &q).is_empty());
        let mut p = Query::new("1%");
        assert_eq!(sheet_hits(&s, &p)[0].field, Field::Param(0));
        p.scope.params = false;
        assert!(sheet_hits(&s, &p).is_empty());
    }

    #[test]
    fn next_wraps_forward_and_back() {
        let s = sheet();
        let hits = sheet_hits(&s, &Query::new("1"));
        // R1 (designator), 10k and 100n (comments), 1% (parameter)
        assert!(hits.len() >= 3);
        let n = hits.len();
        assert_eq!(step(&hits, None, true), Some(0));
        assert_eq!(step(&hits, None, false), Some(n - 1));
        assert_eq!(step(&hits, Some(hits[n - 1]), true), Some(0), "forward wraps to the first");
        assert_eq!(step(&hits, Some(hits[0]), false), Some(n - 1), "back wraps to the last");
        assert_eq!(step(&hits, Some(hits[1]), true), Some(2));
        assert_eq!(step(&[], None, true), None);
    }

    #[test]
    fn replace_in_keeps_the_rest() {
        let q = Query::new("VCC");
        assert_eq!(replace_in("VCC and VCC_IO", &q, "VDD"), "VDD and VDD_IO");
        let mut w = Query::new("VCC");
        w.whole_word = true;
        assert_eq!(replace_in("VCC and VCC_IO", &w, "VDD"), "VDD and VCC_IO");
        assert_eq!(replace_in("abc", &q, "x"), "abc");
    }

    #[test]
    fn replace_all_changes_every_field_and_keeps_the_original() {
        let s = sheet();
        let q = Query::new("VCC");
        let (ns, n) = sheet_replace(&s, &q, "VDD", None, &[]).unwrap();
        assert_eq!(n, 2, "the label and the note");
        assert_eq!(ns.labels[0].text, "VDD_3V3");
        assert_eq!(ns.notes[0].text, "check the VDD");
        assert_eq!(s.labels[0].text, "VCC_3V3", "the original is untouched, so one undo restores it");
    }

    #[test]
    fn replace_one_hit_only() {
        let s = sheet();
        let q = Query::new("VCC");
        let hits = sheet_hits(&s, &q);
        let (ns, n) = sheet_replace(&s, &q, "VDD", Some(&hits[0]), &[]).unwrap();
        assert_eq!(n, 1);
        assert_eq!(ns.labels[0].text, "VDD_3V3");
        assert_eq!(ns.notes[0].text, "check the VCC");
    }

    #[test]
    fn designator_replace_refuses_a_duplicate() {
        let s = sheet();
        let q = Query::new("R2");
        let err = sheet_replace(&s, &q, "C1", None, &[]).unwrap_err();
        assert!(err.contains("C1"), "{err}");
        let err = sheet_replace(&s, &Query::new("R1"), "R9", None, &["R9".to_string()]).unwrap_err();
        assert!(err.contains("another sheet"), "{err}");
        let (ns, _) = sheet_replace(&s, &Query::new("R2"), "R5", None, &[]).unwrap();
        assert_eq!(ns.parts[1].designator, "R5");
    }

    #[test]
    fn multi_part_group_shares_the_designator() {
        let mut s = Sheet::default();
        let mut a = part("U1", "");
        a.group = 7;
        let mut b = part("U1", "");
        b.group = 7;
        s.parts.push(a);
        s.parts.push(b);
        let (ns, _) = sheet_replace(&s, &Query::new("U1"), "U3", None, &[]).unwrap();
        assert!(ns.parts.iter().all(|p| p.designator == "U3"), "both parts of the group are renamed");
    }

    #[test]
    fn board_designator_replace_refuses_a_duplicate() {
        let mut pcb = Pcb::default();
        let fp = pcb.fp_defs.keys().next().cloned().unwrap_or_default();
        let mk = |d: &str| crate::model::Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: fp.clone(),
            designator: d.into(),
            comment: "10k".into(),
            pos: [crate::units::Nm(0), crate::units::Nm(0)],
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
        };
        pcb.footprints.push(mk("R1"));
        pcb.footprints.push(mk("R2"));
        let err = pcb_replace(&pcb, &Query::new("R2"), "R1", None).unwrap_err();
        assert!(err.contains("R1"), "{err}");
        let (np, n) = pcb_replace(&pcb, &Query::new("10"), "22", None).unwrap();
        assert_eq!(n, 2, "both comments");
        assert_eq!(np.footprints[0].comment, "22k");
        assert_eq!(pcb.footprints[0].comment, "10k");
        let hits = pcb_hits(&pcb, &Query::new("R"));
        assert_eq!(hits.len(), 2);
    }
}
