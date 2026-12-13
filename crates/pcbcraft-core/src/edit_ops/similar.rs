//! Find Similar Objects, the board query language and selection memory.
//!
//! * `similar_board`, `similar_footprints`, `similar_parts`: objects that match a reference object on the
//!   enabled criteria. The reference itself is never returned.
//! * `query_board`: a filter over board objects, written as a small expression (grammar below).
//! * `SelectionMemory` and the `memory_*` functions: eight numbered slots per document that hold a
//!   selection as text, so a slot still means something after edits.
//!
//! Query grammar (keywords and names are case-insensitive; precedence from loosest to tightest:
//! `or`, `and`, `not`; parentheses group):
//! ```text
//! expr := and ( "or" and )*
//! and  := not ( "and" not )*
//! not  := "not" not | atom
//! atom := "(" expr ")" | name
//! name := IsTrack | IsVia | IsPad | IsArc | IsFill | IsRegion | IsPour | IsText | IsLine | IsKeepOut
//!       | OnLayer "(" text ")"          layer name, e.g. OnLayer('Top Layer')
//!       | InNet "(" text ")"            net name, e.g. InNet('GND'); unknown names are an error
//!       | Width cmp number              width in mm; objects without a width never match
//! cmp  := "<" | "<=" | ">" | ">=" | "=" | "==" | "!=" | "<>"
//! text := 'single quoted' | "double quoted"   (no escapes)
//! ```
//!
//! Item descriptions (the text form used by selection memory and the MCP tools): `pad R1.1` (designator
//! and pad number), `track 3.0` (track index and segment), `via 2`, `arc 0`, `fill 0`, `region 0`,
//! `pour 0`, `text 0`, `line 0`, `keepout 0`. Pads and footprints are named by designator, so they survive
//! edits; the other kinds are indices and move when earlier objects are deleted.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::model::{BoardItem, DocKind, Layer, NetId, PadDef, PadLayers, Pcb, Project};
use crate::units::Nm;

// ---------------------------------------------------------------- object kinds

/// Object kinds, named the way the query language names them (`IsTrack` ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjKind {
    Track,
    Via,
    Pad,
    Arc,
    Fill,
    Region,
    Pour,
    Text,
    Line,
    KeepOut,
}

const KIND_NAMES: [(&str, ObjKind); 10] = [
    ("IsTrack", ObjKind::Track),
    ("IsVia", ObjKind::Via),
    ("IsPad", ObjKind::Pad),
    ("IsArc", ObjKind::Arc),
    ("IsFill", ObjKind::Fill),
    ("IsRegion", ObjKind::Region),
    ("IsPour", ObjKind::Pour),
    ("IsText", ObjKind::Text),
    ("IsLine", ObjKind::Line),
    ("IsKeepOut", ObjKind::KeepOut),
];

impl ObjKind {
    /// The kind of a board item; `None` for the board outline, which is not a searchable object.
    pub fn of(item: BoardItem) -> Option<ObjKind> {
        Some(match item {
            BoardItem::Pad { .. } => ObjKind::Pad,
            BoardItem::TrackSeg { .. } => ObjKind::Track,
            BoardItem::Via(_) => ObjKind::Via,
            BoardItem::Arc(_) => ObjKind::Arc,
            BoardItem::Fill(_) => ObjKind::Fill,
            BoardItem::Region(_) => ObjKind::Region,
            BoardItem::Pour(_) => ObjKind::Pour,
            BoardItem::Text(_) => ObjKind::Text,
            BoardItem::Line(_) => ObjKind::Line,
            BoardItem::KeepOut(_) => ObjKind::KeepOut,
            BoardItem::Outline => return None,
        })
    }
}

// ---------------------------------------------------------------- board object properties

/// Which properties must match. An enabled criterion must hold for the candidate; a candidate without
/// the property (a via has no width, a track has no footprint) does not match it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SimilarCriteria {
    pub same_kind: bool,
    pub same_layer: bool,
    pub same_net: bool,
    pub same_width: bool,
    /// Pads: the pad's footprint has the same footprint definition.
    pub same_footprint: bool,
    /// Text objects: the same text.
    pub same_value: bool,
}

/// Pad def of pad `pad` of footprint `fp`.
fn pad_def(pcb: &Pcb, fp: usize, pad: usize) -> Option<&PadDef> {
    let def = pcb.fp_defs.get(&pcb.footprints.get(fp)?.footprint)?;
    def.pads.get(pad)
}

/// The layer of an object. Vias and through-hole pads span every copper layer, shown as `MultiLayer`.
/// A pad follows its footprint's side, as `route::auto::pad_layers` does.
fn item_layer(pcb: &Pcb, item: BoardItem) -> Option<Layer> {
    Some(match item {
        BoardItem::Pad { fp, pad } => {
            let bottom = pcb.footprints.get(fp)?.bottom;
            match pad_def(pcb, fp, pad)?.layers {
                PadLayers::Through => Layer::MultiLayer,
                PadLayers::Top if bottom => Layer::Bottom,
                PadLayers::Top => Layer::Top,
                PadLayers::Bottom if bottom => Layer::Top,
                PadLayers::Bottom => Layer::Bottom,
            }
        }
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track)?.layer,
        BoardItem::Via(_) => Layer::MultiLayer,
        BoardItem::Arc(i) => pcb.arcs.get(i)?.layer,
        BoardItem::Fill(i) => pcb.fills.get(i)?.layer,
        BoardItem::Region(i) => pcb.regions.get(i)?.layer,
        BoardItem::Pour(i) => pcb.pours.get(i)?.layer,
        BoardItem::Text(i) => pcb.texts.get(i)?.layer,
        BoardItem::Line(i) => pcb.lines.get(i)?.layer,
        BoardItem::KeepOut(i) => pcb.keepouts.get(i)?.layer.unwrap_or(Layer::KeepOut),
        BoardItem::Outline => return None,
    })
}

/// The net of an object; `None` when it has no net (or the object kind carries none).
fn item_net(pcb: &Pcb, item: BoardItem) -> Option<NetId> {
    let net = match item {
        BoardItem::Pad { fp, pad } => pcb.pad_net(pcb.footprints.get(fp)?, &pad_def(pcb, fp, pad)?.number),
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track)?.net,
        BoardItem::Via(i) => pcb.vias.get(i)?.net,
        BoardItem::Arc(i) => pcb.arcs.get(i)?.net,
        BoardItem::Fill(i) => pcb.fills.get(i)?.net,
        BoardItem::Region(i) => pcb.regions.get(i)?.net,
        BoardItem::Pour(i) => pcb.pours.get(i)?.net,
        BoardItem::Text(_) | BoardItem::Line(_) | BoardItem::KeepOut(_) | BoardItem::Outline => return None,
    };
    (!net.is_none()).then_some(net)
}

/// The width of a track segment, arc or line; `None` for the other kinds.
fn item_width(pcb: &Pcb, item: BoardItem) -> Option<Nm> {
    match item {
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map(|t| t.width),
        BoardItem::Arc(i) => pcb.arcs.get(i).map(|a| a.width),
        BoardItem::Line(i) => pcb.lines.get(i).map(|l| l.width),
        _ => None,
    }
}

/// The footprint definition name of a pad.
fn item_footprint(pcb: &Pcb, item: BoardItem) -> Option<&str> {
    match item {
        BoardItem::Pad { fp, .. } => pcb.footprints.get(fp).map(|f| f.footprint.as_str()),
        _ => None,
    }
}

/// The text of a text object.
fn item_text(pcb: &Pcb, item: BoardItem) -> Option<&str> {
    match item {
        BoardItem::Text(i) => pcb.texts.get(i).map(|t| t.text.as_str()),
        _ => None,
    }
}

/// Equal, and both present.
fn same<T: PartialEq>(a: Option<T>, b: Option<T>) -> bool {
    a.is_some() && a == b
}

/// Every object of the board that Find Similar and the query can return (the outline excluded).
/// Pads come from their footprint definition; a footprint whose definition is missing has no pads here.
pub fn all_board_items(pcb: &Pcb) -> Vec<BoardItem> {
    let mut out = vec![];
    for (fp, f) in pcb.footprints.iter().enumerate() {
        if let Some(def) = pcb.fp_defs.get(&f.footprint) {
            out.extend((0..def.pads.len()).map(|pad| BoardItem::Pad { fp, pad }));
        }
    }
    for (track, t) in pcb.tracks.iter().enumerate() {
        out.extend((0..t.points.len().saturating_sub(1)).map(|seg| BoardItem::TrackSeg { track, seg }));
    }
    out.extend((0..pcb.vias.len()).map(BoardItem::Via));
    out.extend((0..pcb.arcs.len()).map(BoardItem::Arc));
    out.extend((0..pcb.fills.len()).map(BoardItem::Fill));
    out.extend((0..pcb.regions.len()).map(BoardItem::Region));
    out.extend((0..pcb.pours.len()).map(BoardItem::Pour));
    out.extend((0..pcb.texts.len()).map(BoardItem::Text));
    out.extend((0..pcb.lines.len()).map(BoardItem::Line));
    out.extend((0..pcb.keepouts.len()).map(BoardItem::KeepOut));
    out
}

fn matches_criteria(pcb: &Pcb, item: BoardItem, other: BoardItem, c: &SimilarCriteria) -> bool {
    (!c.same_kind || ObjKind::of(other) == ObjKind::of(item))
        && (!c.same_layer || same(item_layer(pcb, item), item_layer(pcb, other)))
        && (!c.same_net || same(item_net(pcb, item), item_net(pcb, other)))
        && (!c.same_width || same(item_width(pcb, item), item_width(pcb, other)))
        && (!c.same_footprint || same(item_footprint(pcb, item), item_footprint(pcb, other)))
        && (!c.same_value || same(item_text(pcb, item), item_text(pcb, other)))
}

/// Every board object similar to `item` under `c`, in `all_board_items` order. `item` itself is left out.
/// With no criterion enabled, every other object matches.
pub fn similar_board(pcb: &Pcb, item: BoardItem, c: &SimilarCriteria) -> Vec<BoardItem> {
    all_board_items(pcb)
        .into_iter()
        .filter(|&o| o != item && matches_criteria(pcb, item, o, c))
        .collect()
}

/// Footprints similar to the footprint with `designator`, as designators (the reference is left out).
/// `same_footprint`: same footprint definition; `same_value`: same comment (the footprint's value);
/// `same_side`: same board side. An unknown designator gives an empty list.
pub fn similar_footprints(pcb: &Pcb, designator: &str, same_footprint: bool, same_value: bool, same_side: bool) -> Vec<String> {
    let Some(r) = pcb.footprints.iter().position(|f| f.designator == designator) else {
        return vec![];
    };
    let r = &pcb.footprints[r];
    pcb.footprints
        .iter()
        .filter(|f| f.designator != designator)
        .filter(|f| !same_footprint || f.footprint == r.footprint)
        .filter(|f| !same_value || f.comment == r.comment)
        .filter(|f| !same_side || f.bottom == r.bottom)
        .map(|f| f.designator.clone())
        .collect()
}

/// Which schematic part properties must match in `similar_parts`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PartCriteria {
    /// The same symbol definition name.
    pub same_symbol: bool,
    /// The same value text.
    pub same_value: bool,
    /// The same library component (parts not placed from the library have none and never match).
    pub same_component: bool,
}

/// Schematic parts across the sheets of `project` similar to the part `designator` of document `from_doc`.
/// Returns (sheet document id, designator). The reference part is left out. An unknown reference gives an
/// empty list.
pub fn similar_parts(project: &Project, from_doc: u64, designator: &str, c: &PartCriteria) -> Vec<(u64, String)> {
    let reference = project.docs.iter().find(|d| d.id == from_doc).and_then(|d| match &d.kind {
        DocKind::Sheet(s) => s.parts.iter().find(|p| p.designator == designator),
        _ => None,
    });
    let Some(r) = reference else { return vec![] };
    let mut out = vec![];
    for d in &project.docs {
        let DocKind::Sheet(s) = &d.kind else { continue };
        for p in &s.parts {
            if d.id == from_doc && p.designator == designator {
                continue;
            }
            let ok = (!c.same_symbol || p.symbol == r.symbol)
                && (!c.same_value || p.value == r.value)
                && (!c.same_component || (!r.component.is_empty() && p.component == r.component));
            if ok {
                out.push((d.id, p.designator.clone()));
            }
        }
    }
    out
}

/// The text form of a board object (see the module comment). `None` for the outline or a stale index.
pub fn describe_board_item(pcb: &Pcb, item: BoardItem) -> Option<String> {
    Some(match item {
        BoardItem::Pad { fp, pad } => format!("pad {}.{}", pcb.footprints.get(fp)?.designator, pad_def(pcb, fp, pad)?.number),
        BoardItem::TrackSeg { track, seg } => {
            let points = pcb.tracks.get(track)?.points.len();
            if seg + 1 >= points {
                return None;
            }
            format!("track {track}.{seg}")
        }
        BoardItem::Via(i) => format!("via {}", checked(i, pcb.vias.len())?),
        BoardItem::Arc(i) => format!("arc {}", checked(i, pcb.arcs.len())?),
        BoardItem::Fill(i) => format!("fill {}", checked(i, pcb.fills.len())?),
        BoardItem::Region(i) => format!("region {}", checked(i, pcb.regions.len())?),
        BoardItem::Pour(i) => format!("pour {}", checked(i, pcb.pours.len())?),
        BoardItem::Text(i) => format!("text {}", checked(i, pcb.texts.len())?),
        BoardItem::Line(i) => format!("line {}", checked(i, pcb.lines.len())?),
        BoardItem::KeepOut(i) => format!("keepout {}", checked(i, pcb.keepouts.len())?),
        BoardItem::Outline => return None,
    })
}

/// `i` when it indexes a list of `len` entries.
fn checked(i: usize, len: usize) -> Option<usize> {
    (i < len).then_some(i)
}

/// Reads an item description (see the module comment) back into a board object of `pcb`.
/// `None` when the text is malformed or names something the board does not have.
pub fn parse_board_item(pcb: &Pcb, text: &str) -> Option<BoardItem> {
    let (kind, rest) = text.trim().split_once(' ')?;
    let rest = rest.trim();
    let index = |len: usize| -> Option<usize> { rest.parse::<usize>().ok().filter(|&i| i < len) };
    Some(match kind.to_ascii_lowercase().as_str() {
        "pad" => {
            let (des, number) = rest.split_once('.')?;
            let fp = pcb.footprints.iter().position(|f| f.designator == des)?;
            let pad = pcb.fp_defs.get(&pcb.footprints[fp].footprint)?.pads.iter().position(|p| p.number == number)?;
            BoardItem::Pad { fp, pad }
        }
        "track" => {
            let (track, seg) = rest.split_once('.')?;
            let track: usize = track.parse().ok()?;
            let seg: usize = seg.parse().ok()?;
            let points = pcb.tracks.get(track)?.points.len();
            if seg + 1 >= points {
                return None;
            }
            BoardItem::TrackSeg { track, seg }
        }
        "via" => BoardItem::Via(index(pcb.vias.len())?),
        "arc" => BoardItem::Arc(index(pcb.arcs.len())?),
        "fill" => BoardItem::Fill(index(pcb.fills.len())?),
        "region" => BoardItem::Region(index(pcb.regions.len())?),
        "pour" => BoardItem::Pour(index(pcb.pours.len())?),
        "text" => BoardItem::Text(index(pcb.texts.len())?),
        "line" => BoardItem::Line(index(pcb.lines.len())?),
        "keepout" => BoardItem::KeepOut(index(pcb.keepouts.len())?),
        _ => return None,
    })
}

// ---------------------------------------------------------------- query language

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl Cmp {
    fn test(self, a: f64, b: f64) -> bool {
        match self {
            Cmp::Lt => a < b,
            Cmp::Le => a <= b,
            Cmp::Gt => a > b,
            Cmp::Ge => a >= b,
            Cmp::Eq => (a - b).abs() < 1e-9,
            Cmp::Ne => (a - b).abs() >= 1e-9,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pred {
    Is(ObjKind),
    OnLayer(String),
    InNet(String),
    /// Width in mm.
    Width(Cmp, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Pred(Pred),
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Word(String),
    Text(String),
    Number(f64),
    Cmp(Cmp),
    Open,
    Close,
}

impl Tok {
    fn describe(&self) -> String {
        match self {
            Tok::Word(w) => format!("'{w}'"),
            Tok::Text(t) => format!("\"{t}\""),
            Tok::Number(n) => format!("the number {n}"),
            Tok::Cmp(_) => "a comparison".into(),
            Tok::Open => "'('".into(),
            Tok::Close => "')'".into(),
        }
    }
}

/// Tokens with their 1-based column.
fn lex(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    let cs: Vec<char> = src.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        let col = i + 1;
        if c.is_whitespace() {
            i += 1;
        } else if c == '(' || c == ')' {
            out.push((if c == '(' { Tok::Open } else { Tok::Close }, col));
            i += 1;
        } else if c == '\'' || c == '"' {
            let len = cs[i + 1..]
                .iter()
                .position(|&x| x == c)
                .ok_or_else(|| format!("Unterminated text starting at column {col}"))?;
            out.push((Tok::Text(cs[i + 1..i + 1 + len].iter().collect()), col));
            i += len + 2;
        } else if matches!(c, '<' | '>' | '=' | '!') {
            let next = cs.get(i + 1).copied();
            let (cmp, len) = match (c, next) {
                ('<', Some('=')) => (Cmp::Le, 2),
                ('<', Some('>')) => (Cmp::Ne, 2),
                ('<', _) => (Cmp::Lt, 1),
                ('>', Some('=')) => (Cmp::Ge, 2),
                ('>', _) => (Cmp::Gt, 1),
                ('=', Some('=')) => (Cmp::Eq, 2),
                ('=', _) => (Cmp::Eq, 1),
                ('!', Some('=')) => (Cmp::Ne, 2),
                _ => return Err(format!("Unexpected '!' at column {col} (write '!=')")),
            };
            out.push((Tok::Cmp(cmp), col));
            i += len;
        } else if c.is_ascii_digit() || c == '-' || c == '.' {
            let mut j = i;
            while j < cs.len() && (cs[j].is_ascii_digit() || cs[j] == '.' || (cs[j] == '-' && j == i)) {
                j += 1;
            }
            let s: String = cs[i..j].iter().collect();
            let v = s.parse::<f64>().map_err(|_| format!("Bad number '{s}' at column {col}"))?;
            out.push((Tok::Number(v), col));
            i = j;
        } else if c.is_alphabetic() || c == '_' {
            let mut j = i;
            while j < cs.len() && (cs[j].is_alphanumeric() || cs[j] == '_') {
                j += 1;
            }
            out.push((Tok::Word(cs[i..j].iter().collect()), col));
            i = j;
        } else {
            return Err(format!("Unexpected character '{c}' at column {col}"));
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&(Tok, usize)> {
        self.toks.get(self.pos)
    }

    fn bump(&mut self) -> Option<(Tok, usize)> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }

    fn at_word(&self, w: &str) -> bool {
        matches!(self.peek(), Some((Tok::Word(s), _)) if s.eq_ignore_ascii_case(w))
    }

    fn or_expr(&mut self) -> Result<Expr, String> {
        let mut e = self.and_expr()?;
        while self.at_word("or") {
            self.pos += 1;
            e = Expr::Or(Box::new(e), Box::new(self.and_expr()?));
        }
        Ok(e)
    }

    fn and_expr(&mut self) -> Result<Expr, String> {
        let mut e = self.not_expr()?;
        while self.at_word("and") {
            self.pos += 1;
            e = Expr::And(Box::new(e), Box::new(self.not_expr()?));
        }
        Ok(e)
    }

    fn not_expr(&mut self) -> Result<Expr, String> {
        if self.at_word("not") {
            self.pos += 1;
            return Ok(Expr::Not(Box::new(self.not_expr()?)));
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<Expr, String> {
        let Some((tok, col)) = self.bump() else {
            return Err("The query ends too soon; a condition is missing".into());
        };
        match tok {
            Tok::Open => {
                let e = self.or_expr()?;
                match self.bump() {
                    Some((Tok::Close, _)) => Ok(e),
                    Some((t, c)) => Err(format!("Expected ')' at column {c}, found {}", t.describe())),
                    None => Err(format!("Missing ')' for the '(' at column {col}")),
                }
            }
            Tok::Word(w) if ["and", "or", "not"].iter().any(|k| w.eq_ignore_ascii_case(k)) => Err(format!("Expected a condition at column {col}, found '{w}'")),
            Tok::Word(w) => self.predicate(&w, col).map(Expr::Pred),
            t => Err(format!("Expected a condition at column {col}, found {}", t.describe())),
        }
    }

    fn quoted_arg(&mut self, name: &str) -> Result<String, String> {
        match self.bump() {
            Some((Tok::Open, _)) => {}
            Some((t, c)) => return Err(format!("Expected '(' after {name} at column {c}, found {}", t.describe())),
            None => return Err(format!("Expected '(' after {name}")),
        }
        let text = match self.bump() {
            Some((Tok::Text(s), _)) => s,
            Some((t, c)) => return Err(format!("Expected a quoted name in {name}(...) at column {c}, found {}", t.describe())),
            None => return Err(format!("Expected a quoted name in {name}(...)")),
        };
        match self.bump() {
            Some((Tok::Close, _)) => Ok(text),
            Some((t, c)) => Err(format!("Expected ')' after {name}('{text}') at column {c}, found {}", t.describe())),
            None => Err(format!("Missing ')' after {name}('{text}')")),
        }
    }

    fn predicate(&mut self, w: &str, col: usize) -> Result<Pred, String> {
        if let Some((_, kind)) = KIND_NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(w)) {
            return Ok(Pred::Is(*kind));
        }
        if w.eq_ignore_ascii_case("OnLayer") {
            return Ok(Pred::OnLayer(self.quoted_arg("OnLayer")?));
        }
        if w.eq_ignore_ascii_case("InNet") {
            return Ok(Pred::InNet(self.quoted_arg("InNet")?));
        }
        if w.eq_ignore_ascii_case("Width") {
            let op = match self.bump() {
                Some((Tok::Cmp(op), _)) => op,
                Some((t, c)) => return Err(format!("Expected a comparison after Width at column {c}, found {}", t.describe())),
                None => return Err("Expected a comparison after Width (for example Width < 0.3)".into()),
            };
            return match self.bump() {
                Some((Tok::Number(v), _)) => Ok(Pred::Width(op, v)),
                Some((t, c)) => Err(format!("Expected a number (mm) at column {c}, found {}", t.describe())),
                None => Err("Expected a number (mm) after the comparison".into()),
            };
        }
        Err(format!("Unknown name '{w}' at column {col}"))
    }
}

/// Parses a board query. Names are checked against a board only when the query runs (`query_board`).
pub fn parse_query(src: &str) -> Result<Expr, String> {
    let toks = lex(src)?;
    if toks.is_empty() {
        return Err("The query is empty".into());
    }
    let mut p = Parser { toks, pos: 0 };
    let e = p.or_expr()?;
    match p.bump() {
        None => Ok(e),
        Some((t, c)) => Err(format!("Unexpected {} at column {c}", t.describe())),
    }
}

/// Layer and net names of the query must exist on `pcb`.
fn check_names(e: &Expr, pcb: &Pcb) -> Result<(), String> {
    match e {
        Expr::And(a, b) | Expr::Or(a, b) => check_names(a, pcb).and(check_names(b, pcb)),
        Expr::Not(a) => check_names(a, pcb),
        Expr::Pred(Pred::OnLayer(name)) => Layer::from_name(name).map(|_| ()).ok_or_else(|| format!("No layer called '{name}'")),
        Expr::Pred(Pred::InNet(name)) => pcb.net_by_name(name).map(|_| ()).ok_or_else(|| format!("No net called '{name}' on this board")),
        Expr::Pred(_) => Ok(()),
    }
}

fn eval(e: &Expr, pcb: &Pcb, item: BoardItem) -> bool {
    match e {
        Expr::And(a, b) => eval(a, pcb, item) && eval(b, pcb, item),
        Expr::Or(a, b) => eval(a, pcb, item) || eval(b, pcb, item),
        Expr::Not(a) => !eval(a, pcb, item),
        Expr::Pred(p) => match p {
            Pred::Is(k) => ObjKind::of(item) == Some(*k),
            Pred::OnLayer(name) => Layer::from_name(name).is_some_and(|l| item_layer(pcb, item) == Some(l)),
            Pred::InNet(name) => pcb.net_by_name(name).is_some_and(|n| item_net(pcb, item) == Some(n)),
            Pred::Width(op, v) => item_width(pcb, item).is_some_and(|w| op.test(w.mm64(), *v)),
        },
    }
}

/// Every board object for which the query `expr` holds, in `all_board_items` order.
pub fn query_board(pcb: &Pcb, expr: &str) -> Result<Vec<BoardItem>, String> {
    let e = parse_query(expr)?;
    check_names(&e, pcb)?;
    Ok(all_board_items(pcb).into_iter().filter(|&item| eval(&e, pcb, item)).collect())
}

// ---------------------------------------------------------------- selection memory

/// Number of selection slots per document.
pub const MEMORY_SLOTS: usize = 8;

/// Eight selection slots (numbered 1 to 8 in the API). Each slot holds item descriptions as text
/// (`pad R1.1`, `track 3.0`, or a designator for a schematic part), not as indices, so a slot still
/// names the same objects after edits that move other objects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectionMemory {
    slots: [Vec<String>; MEMORY_SLOTS],
}

fn slot_index(slot: usize) -> Result<usize, String> {
    if (1..=MEMORY_SLOTS).contains(&slot) {
        Ok(slot - 1)
    } else {
        Err(format!("Slot {slot} does not exist; the slots are 1 to {MEMORY_SLOTS}"))
    }
}

impl SelectionMemory {
    /// Replaces the contents of `slot` (1 to 8).
    pub fn store(&mut self, slot: usize, items: Vec<String>) -> Result<(), String> {
        let i = slot_index(slot)?;
        self.slots[i] = items;
        Ok(())
    }

    /// The texts stored in `slot`; empty for a slot never stored to or cleared.
    pub fn recall(&self, slot: usize) -> Result<&[String], String> {
        Ok(&self.slots[slot_index(slot)?])
    }

    pub fn clear(&mut self, slot: usize) -> Result<(), String> {
        self.slots[slot_index(slot)?].clear();
        Ok(())
    }

    pub fn clear_all(&mut self) {
        self.slots = Default::default();
    }

    /// The slots (1 to 8) that hold something.
    pub fn filled(&self) -> Vec<usize> {
        (1..=MEMORY_SLOTS).filter(|&s| !self.slots[s - 1].is_empty()).collect()
    }
}

/// Selection memory per document id. It is a process-wide static and not part of the workspace file:
/// the editor state in `app.rs` belongs to the shared app code, and this area keeps its own data here.
/// The memory is lost when the app exits.
static MEMORIES: OnceLock<Mutex<HashMap<u64, SelectionMemory>>> = OnceLock::new();

fn memories() -> MutexGuard<'static, HashMap<u64, SelectionMemory>> {
    MEMORIES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner())
}

/// Stores `items` (texts) in `slot` of document `doc`.
pub fn memory_store(doc: u64, slot: usize, items: Vec<String>) -> Result<(), String> {
    memories().entry(doc).or_default().store(slot, items)
}

/// The texts in `slot` of document `doc`.
pub fn memory_recall(doc: u64, slot: usize) -> Result<Vec<String>, String> {
    memories().entry(doc).or_default().recall(slot).map(<[String]>::to_vec)
}

/// Clears `slot` of document `doc`, or every slot when `slot` is `None`.
pub fn memory_clear(doc: u64, slot: Option<usize>) -> Result<(), String> {
    let mut m = memories();
    let mem = m.entry(doc).or_default();
    match slot {
        Some(s) => mem.clear(s),
        None => {
            mem.clear_all();
            Ok(())
        }
    }
}

/// The slots of document `doc` that hold something.
pub fn memory_filled(doc: u64) -> Vec<usize> {
    memories().get(&doc).map(SelectionMemory::filled).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Document, Footprint, FootprintDef, Part, PcbText, Sheet, Track, Via};

    fn pad(number: &str, layers: PadLayers) -> PadDef {
        PadDef {
            number: number.into(),
            pos: [Nm(0), Nm(0)],
            size: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            shape: crate::model::PadShape::Rect,
            hole: Nm(0),
            layers,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: Nm(0),
            ..Default::default()
        }
    }

    fn def(name: &str, pads: Vec<PadDef>) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: name.into(),
            description: String::new(),
            prefix: "U".into(),
            pads,
            graphics: vec![],
            courtyard: [[Nm(0), Nm(0)], [Nm(0), Nm(0)]],
            npth: vec![],
            bodies: vec![],
            show_designator: true,
            ..Default::default()
        }
    }

    fn fp(designator: &str, footprint: &str, comment: &str, bottom: bool) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: footprint.into(),
            designator: designator.into(),
            comment: comment.into(),
            pos: [Nm(0), Nm(0)],
            rot_deg: 0.0,
            bottom,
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

    fn track(layer: Layer, width: f64, net: NetId, a: [f64; 2], b: [f64; 2]) -> Track {
        Track {
            locked: false,
            layer,
            width: Nm::from_mm(width),
            points: vec![[Nm::from_mm(a[0]), Nm::from_mm(a[1])], [Nm::from_mm(b[0]), Nm::from_mm(b[1])]],
            net,
        }
    }

    /// Board: R1 and R2 use "R0603", R3 uses "C0603" (pads 1 and 2 each). R1.1 and R2.1 are on GND.
    /// Tracks: 0 Top 0.2 GND, 1 Top 0.2 GND, 2 Bottom 0.2 GND, 3 Top 0.3 GND, 4 Top 0.2 VCC.
    /// Via 0 on GND; text 0 "A", text 1 "A", text 2 "B".
    fn board() -> Pcb {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        p.fp_defs
            .insert("R0603".into(), def("R0603", vec![pad("1", PadLayers::Top), pad("2", PadLayers::Top)]));
        p.fp_defs
            .insert("C0603".into(), def("C0603", vec![pad("1", PadLayers::Top), pad("2", PadLayers::Through)]));
        p.footprints.push(fp("R1", "R0603", "10k", false));
        p.footprints.push(fp("R2", "R0603", "10k", true));
        p.footprints.push(fp("C3", "C0603", "100n", false));
        p.set_pad_net(0, "1", gnd);
        p.set_pad_net(1, "1", gnd);
        p.tracks.push(track(Layer::Top, 0.2, gnd, [0.0, 0.0], [1.0, 0.0]));
        p.tracks.push(track(Layer::Top, 0.2, gnd, [0.0, 1.0], [1.0, 1.0]));
        p.tracks.push(track(Layer::Bottom, 0.2, gnd, [0.0, 2.0], [1.0, 2.0]));
        p.tracks.push(track(Layer::Top, 0.3, gnd, [0.0, 3.0], [1.0, 3.0]));
        p.tracks.push(track(Layer::Top, 0.2, vcc, [0.0, 4.0], [1.0, 4.0]));
        p.vias.push(Via {
            pos: [Nm(0), Nm(0)],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: gnd,
            ..Default::default()
        });
        let text = |layer, s: &str| PcbText {
            locked: false,
            rot_deg: 0.0,
            layer,
            pos: [Nm(0), Nm(0)],
            text: s.into(),
            height: Nm::from_mm(1.0),
            style: None,
        };
        p.texts.push(text(Layer::TopOverlay, "A"));
        p.texts.push(text(Layer::TopOverlay, "A"));
        p.texts.push(text(Layer::TopOverlay, "B"));
        p
    }

    fn crit(f: impl FnOnce(&mut SimilarCriteria)) -> SimilarCriteria {
        let mut c = SimilarCriteria::default();
        f(&mut c);
        c
    }

    #[test]
    fn similar_same_kind_layer_net_width() {
        let p = board();
        let t0 = BoardItem::TrackSeg { track: 0, seg: 0 };
        let all = crit(|c| {
            c.same_kind = true;
            c.same_layer = true;
            c.same_net = true;
            c.same_width = true;
        });
        assert_eq!(similar_board(&p, t0, &all), vec![BoardItem::TrackSeg { track: 1, seg: 0 }]);
        // Without the width criterion the 0.3 mm track joins in.
        let no_width = crit(|c| {
            c.same_kind = true;
            c.same_layer = true;
            c.same_net = true;
        });
        assert_eq!(
            similar_board(&p, t0, &no_width),
            vec![BoardItem::TrackSeg { track: 1, seg: 0 }, BoardItem::TrackSeg { track: 3, seg: 0 }]
        );
    }

    #[test]
    fn similar_layer_only_and_kind_off() {
        let p = board();
        let t0 = BoardItem::TrackSeg { track: 0, seg: 0 };
        // Top-layer objects: R1.1, R1.2 and C3.1 (pads on the top side), tracks 1, 3 and 4. The bottom
        // footprint's pads are on Bottom, the through-hole pad and the via are Multi-Layer, track 2 is Bottom.
        let layer = crit(|c| c.same_layer = true);
        assert_eq!(
            similar_board(&p, t0, &layer),
            vec![
                BoardItem::Pad { fp: 0, pad: 0 },
                BoardItem::Pad { fp: 0, pad: 1 },
                BoardItem::Pad { fp: 2, pad: 0 },
                BoardItem::TrackSeg { track: 1, seg: 0 },
                BoardItem::TrackSeg { track: 3, seg: 0 },
                BoardItem::TrackSeg { track: 4, seg: 0 },
            ]
        );
    }

    #[test]
    fn similar_net_without_kind_includes_other_kinds() {
        let p = board();
        let t0 = BoardItem::TrackSeg { track: 0, seg: 0 };
        let net = crit(|c| c.same_net = true);
        let got = similar_board(&p, t0, &net);
        assert!(got.contains(&BoardItem::Via(0)));
        assert!(got.contains(&BoardItem::Pad { fp: 0, pad: 0 }));
        assert!(got.contains(&BoardItem::Pad { fp: 1, pad: 0 }));
        assert!(!got.contains(&BoardItem::TrackSeg { track: 4, seg: 0 }));
        assert!(!got.contains(&t0));
    }

    #[test]
    fn similar_footprint_pads_by_definition() {
        let p = board();
        let pad_r1 = BoardItem::Pad { fp: 0, pad: 0 };
        let c = crit(|c| {
            c.same_kind = true;
            c.same_footprint = true;
        });
        // R1.2 and both pads of R2 use R0603; C3's pads do not.
        assert_eq!(
            similar_board(&p, pad_r1, &c),
            vec![
                BoardItem::Pad { fp: 0, pad: 1 },
                BoardItem::Pad { fp: 1, pad: 0 },
                BoardItem::Pad { fp: 1, pad: 1 }
            ]
        );
        // Tracks have no footprint, so a footprint criterion finds nothing for them.
        let t = BoardItem::TrackSeg { track: 0, seg: 0 };
        assert!(similar_board(&p, t, &crit(|c| c.same_footprint = true)).is_empty());
    }

    #[test]
    fn similar_pad_layer_follows_side() {
        let p = board();
        // R2 is on the bottom side: its Top pads are on the Bottom layer, so R1.1 (Top) is not similar by layer.
        let c = crit(|c| c.same_layer = true);
        let got = similar_board(&p, BoardItem::Pad { fp: 0, pad: 0 }, &c);
        assert!(!got.contains(&BoardItem::Pad { fp: 1, pad: 0 }));
        assert!(got.contains(&BoardItem::Pad { fp: 2, pad: 0 }));
        // C3.2 is through-hole: Multi-Layer, never similar to a Top pad.
        assert!(!got.contains(&BoardItem::Pad { fp: 2, pad: 1 }));
    }

    #[test]
    fn similar_text_value() {
        let p = board();
        let c = crit(|c| c.same_value = true);
        assert_eq!(similar_board(&p, BoardItem::Text(0), &c), vec![BoardItem::Text(1)]);
        assert!(similar_board(&p, BoardItem::Text(2), &c).is_empty());
    }

    #[test]
    fn similar_footprints_flags() {
        let p = board();
        assert_eq!(similar_footprints(&p, "R1", true, false, false), vec!["R2".to_string()]);
        assert_eq!(similar_footprints(&p, "R1", true, true, false), vec!["R2".to_string()]);
        assert!(similar_footprints(&p, "R1", true, true, true).is_empty());
        assert_eq!(similar_footprints(&p, "R1", false, false, false), vec!["R2".to_string(), "C3".to_string()]);
        // Same value (comment) only: C3 has "100n", nothing else does.
        assert!(similar_footprints(&p, "C3", false, true, false).is_empty());
        // Same side only: C3 and R1 are on top; R2 is on the bottom.
        assert_eq!(similar_footprints(&p, "C3", false, false, true), vec!["R1".to_string()]);
        assert!(similar_footprints(&p, "NOPE", false, false, false).is_empty());
    }

    fn part(designator: &str, symbol: &str, value: &str, component: &str) -> Part {
        Part {
            uid: 0,
            symbol: symbol.into(),
            pos: [0.0, 0.0],
            rot: 0,
            designator: designator.into(),
            value: value.into(),
            description: String::new(),
            component: component.into(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        }
    }

    fn sheet_with(parts: Vec<Part>) -> DocKind {
        DocKind::Sheet(Box::new(Sheet { parts, ..Sheet::default() }))
    }

    #[test]
    fn similar_parts_across_sheets() {
        let mut proj = Project::new("P".into());
        proj.docs.push(Document {
            id: 1,
            name: "a.SchDoc".into(),
            kind: sheet_with(vec![
                part("R1", "Resistor", "10k", "R-10k"),
                part("R2", "Resistor", "4k7", ""),
                part("C1", "Capacitor", "10k", "R-10k"),
            ]),
        });
        proj.docs.push(Document {
            id: 2,
            name: "b.SchDoc".into(),
            kind: sheet_with(vec![part("R9", "Resistor", "10k", "R-10k"), part("R10", "Resistor", "10k", "")]),
        });
        proj.docs.push(Document {
            id: 3,
            name: "c.PcbDoc".into(),
            kind: DocKind::Bom,
        });
        let by_symbol = PartCriteria {
            same_symbol: true,
            ..Default::default()
        };
        assert_eq!(
            similar_parts(&proj, 1, "R1", &by_symbol),
            vec![(1, "R2".to_string()), (2, "R9".to_string()), (2, "R10".to_string())]
        );
        let by_value = PartCriteria {
            same_value: true,
            ..Default::default()
        };
        assert_eq!(
            similar_parts(&proj, 1, "R1", &by_value),
            vec![(1, "C1".to_string()), (2, "R9".to_string()), (2, "R10".to_string())]
        );
        let by_component = PartCriteria {
            same_component: true,
            ..Default::default()
        };
        assert_eq!(similar_parts(&proj, 1, "R1", &by_component), vec![(1, "C1".to_string()), (2, "R9".to_string())]);
        // R2 has no component, so "same component" never matches it.
        assert!(similar_parts(&proj, 1, "R2", &by_component).is_empty());
        assert!(similar_parts(&proj, 1, "ZZ", &by_symbol).is_empty());
    }

    #[test]
    fn query_precedence_and_grouping() {
        // not binds tighter than and, and binds tighter than or.
        let e = parse_query("IsTrack or IsVia and not IsPad").unwrap();
        assert_eq!(
            e,
            Expr::Or(
                Box::new(Expr::Pred(Pred::Is(ObjKind::Track))),
                Box::new(Expr::And(
                    Box::new(Expr::Pred(Pred::Is(ObjKind::Via))),
                    Box::new(Expr::Not(Box::new(Expr::Pred(Pred::Is(ObjKind::Pad)))))
                )),
            )
        );
        // Parentheses regroup.
        let e = parse_query("(IsTrack or IsVia) and not IsPad").unwrap();
        assert!(matches!(e, Expr::And(..)));
        // and/or chains are left-associative.
        let e = parse_query("IsTrack and IsVia and IsPad").unwrap();
        assert_eq!(
            e,
            Expr::And(
                Box::new(Expr::And(
                    Box::new(Expr::Pred(Pred::Is(ObjKind::Track))),
                    Box::new(Expr::Pred(Pred::Is(ObjKind::Via)))
                )),
                Box::new(Expr::Pred(Pred::Is(ObjKind::Pad))),
            )
        );
        // Keywords and names ignore case; comparison spellings are equivalent.
        assert_eq!(parse_query("istrack AND NOT isvia").unwrap(), parse_query("IsTrack and not IsVia").unwrap());
        assert_eq!(parse_query("Width <> 0.3").unwrap(), Expr::Pred(Pred::Width(Cmp::Ne, 0.3)));
        assert_eq!(parse_query("Width != 0.3").unwrap(), Expr::Pred(Pred::Width(Cmp::Ne, 0.3)));
        assert_eq!(parse_query("Width == -1").unwrap(), Expr::Pred(Pred::Width(Cmp::Eq, -1.0)));
        assert_eq!(parse_query("OnLayer(\"Top Layer\")").unwrap(), Expr::Pred(Pred::OnLayer("Top Layer".into())));
    }

    #[test]
    fn query_parse_errors() {
        let cases = [
            ("", "empty"),
            ("IsTrack and", "ends too soon"),
            ("IsTrack )", "Unexpected ')'"),
            ("(IsTrack", "Missing ')'"),
            ("OnLayer('Top Layer", "Unterminated"),
            ("OnLayer('Top Layer'", "Missing ')'"),
            ("InNet GND", "Expected '('"),
            ("Foo", "Unknown name 'Foo'"),
            ("Width 0.3", "Expected a comparison"),
            ("Width < abc", "Expected a number"),
            ("Width <", "Expected a number"),
            ("IsTrack ! IsVia", "Unexpected '!'"),
            ("IsTrack and or IsVia", "Expected a condition"),
            ("IsTrack IsVia", "Unexpected 'IsVia'"),
            ("Width < 0.3.4", "Bad number"),
            ("IsTrack $", "Unexpected character '$'"),
        ];
        for (src, want) in cases {
            let err = parse_query(src).expect_err(src);
            assert!(err.contains(want), "{src:?} gave {err:?}, expected it to mention {want:?}");
        }
    }

    #[test]
    fn query_board_filters_and_checks_names() {
        let p = board();
        let got = query_board(&p, "IsTrack and Width < 0.3 and InNet('GND') and OnLayer('Top Layer')").unwrap();
        assert_eq!(got, vec![BoardItem::TrackSeg { track: 0, seg: 0 }, BoardItem::TrackSeg { track: 1, seg: 0 }]);
        // Width is only for objects that have one; a via never matches.
        assert!(query_board(&p, "IsVia and Width < 100").unwrap().is_empty());
        // Or and not.
        let vias_or_bottom = query_board(&p, "IsVia or OnLayer('Bottom Layer')").unwrap();
        // R2 is on the bottom side, so its (Top-defined) pads are on Bottom too.
        assert_eq!(
            vias_or_bottom,
            vec![
                BoardItem::Pad { fp: 1, pad: 0 },
                BoardItem::Pad { fp: 1, pad: 1 },
                BoardItem::TrackSeg { track: 2, seg: 0 },
                BoardItem::Via(0)
            ]
        );
        let not_gnd_tracks = query_board(&p, "IsTrack and not InNet('GND')").unwrap();
        assert_eq!(not_gnd_tracks, vec![BoardItem::TrackSeg { track: 4, seg: 0 }]);
        // Pads on GND: R1.1 and R2.1 (the via is not a pad).
        assert_eq!(
            query_board(&p, "IsPad and InNet('GND')").unwrap(),
            vec![BoardItem::Pad { fp: 0, pad: 0 }, BoardItem::Pad { fp: 1, pad: 0 }]
        );
        // Unknown names are errors, not empty results.
        assert_eq!(query_board(&p, "InNet('NOPE')").unwrap_err(), "No net called 'NOPE' on this board");
        assert_eq!(query_board(&p, "OnLayer('Sideways')").unwrap_err(), "No layer called 'Sideways'");
        assert!(query_board(&p, "IsTrack and").is_err());
    }

    #[test]
    fn item_descriptions_round_trip() {
        let p = board();
        let items = [
            BoardItem::Pad { fp: 1, pad: 1 },
            BoardItem::TrackSeg { track: 3, seg: 0 },
            BoardItem::Via(0),
            BoardItem::Text(2),
        ];
        for it in items {
            let text = describe_board_item(&p, it).unwrap();
            assert_eq!(parse_board_item(&p, &text), Some(it), "{text}");
        }
        assert_eq!(describe_board_item(&p, BoardItem::Pad { fp: 1, pad: 0 }).as_deref(), Some("pad R2.1"));
        assert_eq!(describe_board_item(&p, BoardItem::Via(9)), None);
        assert_eq!(describe_board_item(&p, BoardItem::Outline), None);
        assert_eq!(parse_board_item(&p, "pad R2.7"), None);
        assert_eq!(parse_board_item(&p, "track 0.5"), None);
        assert_eq!(parse_board_item(&p, "via 1"), None);
        assert_eq!(parse_board_item(&p, "widget 0"), None);
        assert_eq!(parse_board_item(&p, "pad"), None);
    }

    #[test]
    fn memory_slots_store_recall_clear() {
        let mut m = SelectionMemory::default();
        assert!(m.recall(1).unwrap().is_empty());
        m.store(1, vec!["pad R1.1".into(), "via 0".into()]).unwrap();
        m.store(8, vec!["pad R3.2".into()]).unwrap();
        assert_eq!(m.recall(1).unwrap(), ["pad R1.1".to_string(), "via 0".to_string()]);
        assert_eq!(m.filled(), vec![1, 8]);
        // Storing replaces.
        m.store(1, vec!["text 0".into()]).unwrap();
        assert_eq!(m.recall(1).unwrap(), ["text 0".to_string()]);
        m.clear(8).unwrap();
        assert_eq!(m.filled(), vec![1]);
        m.clear_all();
        assert!(m.filled().is_empty());
        // Slots are 1 to 8.
        assert!(m.store(0, vec![]).is_err());
        assert!(m.store(9, vec![]).is_err());
        assert!(m.recall(0).is_err());
        assert!(m.clear(9).is_err());
    }

    #[test]
    fn memory_per_document() {
        // Test documents use ids no other test uses: the static is shared by the test threads.
        let (a, b) = (910_001, 910_002);
        memory_store(a, 2, vec!["pad R1.1".into()]).unwrap();
        assert_eq!(memory_recall(a, 2).unwrap(), vec!["pad R1.1".to_string()]);
        assert!(memory_recall(b, 2).unwrap().is_empty());
        memory_store(b, 2, vec!["designator R9".into()]).unwrap();
        assert_eq!(memory_recall(a, 2).unwrap(), vec!["pad R1.1".to_string()]);
        assert_eq!(memory_filled(a), vec![2]);
        memory_clear(a, Some(2)).unwrap();
        assert!(memory_recall(a, 2).unwrap().is_empty());
        assert_eq!(memory_recall(b, 2).unwrap(), vec!["designator R9".to_string()]);
        memory_clear(b, None).unwrap();
        assert!(memory_filled(b).is_empty());
        assert!(memory_store(a, 0, vec![]).is_err());
    }
}
