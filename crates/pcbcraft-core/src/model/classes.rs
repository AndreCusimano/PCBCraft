//! Component classes (named groups of designators, `Pcb.component_classes`) and net classes
//! management (`Pcb.net_classes` and `Net.class`), plus rooms built from a component class and the
//! checks that tie classes to rule scopes. Everything is an `impl Pcb` method; the MCP tools in
//! `app/mcp_classes.rs` call them through the board's undo history.
//!
//! Rules: a `Scope::ComponentClass` matches the pads of its member components (see `item_props`);
//! a `Scope::NetClass` matches the nets of that class. Removing or renaming a class leaves the
//! rules that name it alone, except that renames rewrite those scopes. `class_problems` reports
//! rules that name a missing class (validation warns; nothing is changed automatically).

use super::{ClassKind, ComponentClass, Footprint, Layer, NetClass, NetId, ObjectClass, Pcb, Room, RuleSet, Scope};
use crate::units::{Nm, Pt};

type Res<T = ()> = Result<T, String>;

fn clean_name(name: &str, what: &str) -> Res<String> {
    let n = name.trim();
    if n.is_empty() {
        Err(format!("A {what} needs a name"))
    } else {
        Ok(n.to_string())
    }
}

/// Calls `f` on every leaf scope of `s` (the parts of an `And`, recursively).
fn for_each_leaf(s: &mut Scope, f: &mut dyn FnMut(&mut Scope)) {
    match s {
        Scope::And(parts) => parts.iter_mut().for_each(|p| for_each_leaf(p, f)),
        _ => f(s),
    }
}

/// Calls `f` on every leaf scope of every rule (both `scope` and `scope2`).
fn for_each_rule_scope(rules: &mut RuleSet, mut f: impl FnMut(&mut Scope)) {
    for r in &mut rules.rules {
        for_each_leaf(&mut r.scope, &mut f);
        for_each_leaf(&mut r.scope2, &mut f);
    }
}

/// The leaf scopes of `s`, the parts of an `And` included.
fn leaves<'a>(s: &'a Scope, out: &mut Vec<&'a Scope>) {
    match s {
        Scope::And(parts) => parts.iter().for_each(|p| leaves(p, out)),
        leaf => out.push(leaf),
    }
}

/// Courtyard corners of a placed footprint in board millimetres, the same transform as the DRC
/// (bottom side mirrored in x, then rotated about the position). Without a definition the
/// position itself stands for the courtyard.
fn courtyard_points(pcb: &Pcb, f: &Footprint) -> Vec<[f64; 2]> {
    let Some(def) = pcb.def_of(f) else { return vec![f.pos.map(Nm::mm64)] };
    let [a, b] = [def.courtyard[0].map(Nm::mm64), def.courtyard[1].map(Nm::mm64)];
    let (s, c) = f64::from(f.rot_deg).to_radians().sin_cos();
    let [px, py] = f.pos.map(Nm::mm64);
    [[a[0], a[1]], [b[0], a[1]], [b[0], b[1]], [a[0], b[1]]]
        .into_iter()
        .map(|p| {
            let x = if f.bottom { -p[0] } else { p[0] };
            [px + x * c - p[1] * s, py + x * s + p[1] * c]
        })
        .collect()
}

impl Pcb {
    /// The component class called `name`, if any.
    pub fn component_class(&self, name: &str) -> Option<&ComponentClass> {
        self.component_classes.iter().find(|c| c.name == name)
    }

    fn component_class_mut(&mut self, name: &str) -> Res<&mut ComponentClass> {
        self.component_classes
            .iter_mut()
            .find(|c| c.name == name)
            .ok_or_else(|| format!("No component class called {name}"))
    }

    /// Adds an empty component class. Names are unique and not empty.
    pub fn add_component_class(&mut self, name: &str) -> Res {
        let name = clean_name(name, "component class")?;
        if self.component_class(&name).is_some() {
            return Err(format!("A component class called {name} already exists"));
        }
        self.component_classes.push(ComponentClass { name, members: vec![] });
        Ok(())
    }

    /// Deletes a component class. Rules scoped to it are left alone; `class_problems` reports them.
    pub fn remove_component_class(&mut self, name: &str) -> Res {
        let before = self.component_classes.len();
        self.component_classes.retain(|c| c.name != name);
        if self.component_classes.len() == before {
            return Err(format!("No component class called {name}"));
        }
        Ok(())
    }

    /// Renames a component class and rewrites every `Scope::ComponentClass` naming it in the rules.
    pub fn rename_component_class(&mut self, old: &str, new: &str) -> Res {
        let new = clean_name(new, "component class")?;
        if self.component_class(old).is_none() {
            return Err(format!("No component class called {old}"));
        }
        if new != old && self.component_class(&new).is_some() {
            return Err(format!("A component class called {new} already exists"));
        }
        for c in &mut self.component_classes {
            if c.name == old {
                c.name = new.clone();
            }
        }
        for_each_rule_scope(&mut self.rules, |s| {
            if let Scope::ComponentClass(c) = s {
                if c.as_str() == old {
                    *c = new.clone();
                }
            }
        });
        Ok(())
    }

    /// Checks that every designator is on the board, then adds the ones not yet in the class.
    /// Returns how many were added.
    pub fn add_to_class(&mut self, class: &str, designators: &[String]) -> Res<usize> {
        let designators = self.known_designators(designators)?;
        let c = self.component_class_mut(class)?;
        let mut added = 0;
        for d in designators {
            if !c.members.contains(&d) {
                c.members.push(d);
                added += 1;
            }
        }
        Ok(added)
    }

    /// Removes designators from a class. Returns how many were members.
    pub fn remove_from_class(&mut self, class: &str, designators: &[String]) -> Res<usize> {
        let c = self.component_class_mut(class)?;
        let before = c.members.len();
        c.members.retain(|m| !designators.iter().any(|d| d.trim() == m.as_str()));
        Ok(before - c.members.len())
    }

    /// Replaces the members of a class. Every designator must be on the board.
    pub fn set_class_members(&mut self, class: &str, members: &[String]) -> Res {
        let members = self.known_designators(members)?;
        let mut unique: Vec<String> = vec![];
        for m in members {
            if !unique.contains(&m) {
                unique.push(m);
            }
        }
        self.component_class_mut(class)?.members = unique;
        Ok(())
    }

    /// The trimmed designators, each checked against the footprints on the board.
    fn known_designators(&self, designators: &[String]) -> Res<Vec<String>> {
        let mut out = vec![];
        let mut missing = vec![];
        for d in designators {
            let d = d.trim();
            if d.is_empty() {
                continue;
            }
            if self.footprints.iter().any(|f| f.designator == d) {
                out.push(d.to_string());
            } else {
                missing.push(d.to_string());
            }
        }
        if missing.is_empty() {
            Ok(out)
        } else {
            Err(format!("Not on the board: {}", missing.join(", ")))
        }
    }

    /// The names of the component classes that list `designator` as a member.
    pub fn classes_of(&self, designator: &str) -> Vec<&str> {
        self.component_classes
            .iter()
            .filter(|c| c.members.iter().any(|m| m == designator))
            .map(|c| c.name.as_str())
            .collect()
    }

    /// Follows a designator change (annotation): renames the member in every component class and
    /// the `Scope::Component` rules naming the old designator. Does nothing when there is no match.
    /// The annotation tools are not wired to it yet; they call it when they rename a designator.
    pub fn rename_member(&mut self, old: &str, new: &str) {
        let new = new.trim();
        for c in &mut self.component_classes {
            if !c.members.iter().any(|m| m == old) {
                continue;
            }
            let mut unique: Vec<String> = Vec::with_capacity(c.members.len());
            for m in c.members.drain(..) {
                let m = if m == old { new.to_string() } else { m };
                if !unique.contains(&m) {
                    unique.push(m);
                }
            }
            c.members = unique;
        }
        for_each_rule_scope(&mut self.rules, |s| {
            if let Scope::Component(d) = s {
                if d.as_str() == old {
                    *d = new.to_string();
                }
            }
        });
    }

    /// The nets of net class `class`. Nets whose class is missing count as "Default", the class
    /// they fall back to.
    pub fn net_class_members(&self, class: &str) -> Vec<NetId> {
        let is_default = class == NetClass::DEFAULT;
        self.nets
            .iter()
            .filter(|n| n.class == class || (is_default && !self.net_classes.iter().any(|c| c.name == n.class)))
            .map(|n| n.id)
            .collect()
    }

    /// Puts the net called `net` into class `class`. Both must exist.
    pub fn add_net_to_class(&mut self, net: &str, class: &str) -> Res {
        if !self.net_classes.iter().any(|c| c.name == class) {
            return Err(format!("No net class called {class}"));
        }
        let id = self.net_by_name(net.trim()).ok_or_else(|| format!("No net called {}", net.trim()))?;
        if let Some(n) = self.nets.iter_mut().find(|n| n.id == id) {
            n.class = class.to_string();
        }
        Ok(())
    }

    /// Renames a net class: the class itself, the nets in it, and the `Scope::NetClass` rules.
    /// "Default" cannot be renamed, since nets without a class fall back to it.
    pub fn rename_net_class(&mut self, old: &str, new: &str) -> Res {
        if old == NetClass::DEFAULT {
            return Err(format!("The {} net class cannot be renamed", NetClass::DEFAULT));
        }
        let new = clean_name(new, "net class")?;
        if !self.net_classes.iter().any(|c| c.name == old) {
            return Err(format!("No net class called {old}"));
        }
        if new != old && self.net_classes.iter().any(|c| c.name == new) {
            return Err(format!("A net class called {new} already exists"));
        }
        for c in &mut self.net_classes {
            if c.name == old {
                c.name = new.clone();
            }
        }
        for n in &mut self.nets {
            if n.class == old {
                n.class = new.clone();
            }
        }
        for_each_rule_scope(&mut self.rules, |s| {
            if let Scope::NetClass(c) = s {
                if c.as_str() == old {
                    *c = new.clone();
                }
            }
        });
        Ok(())
    }

    /// Adds net `net` to the extra class `class` (`Net.classes`). Its primary class is left as it is,
    /// so a class already in `Net.class` is not repeated. The class must exist.
    pub fn add_net_to_extra_class(&mut self, net: NetId, class: &str) -> Res {
        if !self.net_classes.iter().any(|c| c.name == class) {
            return Err(format!("No net class called {class}"));
        }
        let n = self.nets.iter_mut().find(|n| n.id == net).ok_or_else(|| format!("No net with id {}", net.0))?;
        if !n.in_class(class) {
            n.classes.push(class.to_string());
        }
        Ok(())
    }

    /// Takes net `net` out of the extra class `class`. The primary class (`Net.class`) is not changed
    /// here; a net that is in no other class stays in its primary one.
    pub fn remove_net_from_extra_class(&mut self, net: NetId, class: &str) -> Res {
        let n = self.nets.iter_mut().find(|n| n.id == net).ok_or_else(|| format!("No net with id {}", net.0))?;
        n.classes.retain(|c| c != class);
        Ok(())
    }

    /// Deletes a net class. Its nets fall back to "Default"; rules scoped to it are left alone.
    /// "Default" cannot be removed.
    pub fn remove_net_class(&mut self, name: &str) -> Res {
        if name == NetClass::DEFAULT {
            return Err(format!("The {} net class cannot be removed", NetClass::DEFAULT));
        }
        let before = self.net_classes.len();
        self.net_classes.retain(|c| c.name != name);
        if self.net_classes.len() == before {
            return Err(format!("No net class called {name}"));
        }
        for n in &mut self.nets {
            if n.class == name {
                n.class = NetClass::DEFAULT.to_string();
            }
        }
        Ok(())
    }

    /// Creates a room around the placed members of a component class: the bounding box of their
    /// courtyards grown by `margin_mm`, holding their footprint uids. The room is named after the
    /// class (numbered when the name is taken) and sits on the Bottom Layer when every member is on
    /// the bottom side, else on the Top Layer. Returns the index of the new room.
    pub fn room_from_class(&mut self, class: &str, margin_mm: f64) -> Res<usize> {
        if !margin_mm.is_finite() || margin_mm < 0.0 {
            return Err("'margin' must be a number of mm, zero or more".into());
        }
        let c = self.component_class(class).ok_or_else(|| format!("No component class called {class}"))?;
        let members: Vec<&Footprint> = self.footprints.iter().filter(|f| c.members.contains(&f.designator)).collect();
        if members.is_empty() {
            return Err(format!("Component class {class} has no placed components"));
        }
        if members.iter().any(|f| f.uid == 0) {
            return Err("The components have no uid yet; the board needs its uids assigned first".into());
        }
        let points: Vec<[f64; 2]> = members.iter().flat_map(|f| courtyard_points(self, f)).collect();
        let lo = [0usize, 1].map(|k| points.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min) - margin_mm);
        let hi = [0usize, 1].map(|k| points.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max) + margin_mm);
        let outline: Vec<Pt> = [[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]]
            .into_iter()
            .map(|p| p.map(Nm::from_mm))
            .collect();
        let bottom = members.iter().all(|f| f.bottom);
        let uids: Vec<u64> = members.iter().map(|f| f.uid).collect();

        let mut name = class.to_string();
        let mut n = 2;
        while self.rooms.iter().any(|r| r.name == name) {
            name = format!("{class} {n}");
            n += 1;
        }
        self.rooms.push(Room {
            locked: false,
            name,
            bottom,
            outline,
            components: uids,
            sheet: String::new(),
        });
        Ok(self.rooms.len() - 1)
    }

    /// The layer classes (`ObjectClass` of kind Layer) whose layers include `layer`.
    pub fn layer_classes_of(&self, layer: Layer) -> Vec<String> {
        self.object_classes
            .iter()
            .filter(|c| c.kind == ClassKind::Layer && c.layers.contains(&layer))
            .map(|c| c.name.clone())
            .collect()
    }

    /// The object class `name` of `kind` (Via, Pad or Layer).
    fn object_class_index(&self, kind: ClassKind, name: &str) -> Res<usize> {
        self.object_classes
            .iter()
            .position(|c| c.kind == kind && c.name == name)
            .ok_or_else(|| format!("No {} called {name}", kind.name()))
    }

    /// Creates an empty via, pad or layer class and returns its name (numbered when the name is taken).
    /// Net and component classes have their own functions.
    pub fn add_object_class(&mut self, kind: ClassKind, name: &str) -> Res<String> {
        if matches!(kind, ClassKind::Net | ClassKind::Component) {
            return Err(format!("{} are added with the net and component class functions", kind.name()));
        }
        let name = clean_name(name, "class")?;
        if self.object_classes.iter().any(|c| c.kind == kind && c.name == name) {
            return Err(format!("A {} called {name} already exists", kind.name()));
        }
        self.object_classes.push(ObjectClass {
            name: name.clone(),
            kind,
            layers: vec![],
        });
        Ok(name)
    }

    /// Renames an object class. The members (`Via.classes`, `Footprint.pad_classes`) and the rule
    /// scopes that name it follow the new name.
    pub fn rename_object_class(&mut self, kind: ClassKind, old: &str, new: &str) -> Res {
        let i = self.object_class_index(kind, old)?;
        let new = clean_name(new, "class")?;
        if new != old && self.object_classes.iter().any(|c| c.kind == kind && c.name == new) {
            return Err(format!("A {} called {new} already exists", kind.name()));
        }
        self.object_classes[i].name = new.clone();
        match kind {
            ClassKind::Via => {
                for v in &mut self.vias {
                    for c in v.classes.iter_mut().filter(|c| c.as_str() == old) {
                        *c = new.clone();
                    }
                }
            }
            ClassKind::Pad => {
                for f in &mut self.footprints {
                    for (_, cs) in &mut f.pad_classes {
                        for c in cs.iter_mut().filter(|c| c.as_str() == old) {
                            *c = new.clone();
                        }
                    }
                }
            }
            _ => {}
        }
        for_each_rule_scope(&mut self.rules, |s| match (kind, &mut *s) {
            (ClassKind::Via, Scope::ViaClass(c)) | (ClassKind::Pad, Scope::PadClass(c)) | (ClassKind::Layer, Scope::LayerClass(c)) if c.as_str() == old => {
                *c = new.clone();
            }
            _ => {}
        });
        Ok(())
    }

    /// Deletes an object class. Its members lose the class; rules scoped to it are left alone (like
    /// the net class delete).
    pub fn remove_object_class(&mut self, kind: ClassKind, name: &str) -> Res {
        let i = self.object_class_index(kind, name)?;
        self.object_classes.remove(i);
        match kind {
            ClassKind::Via => self.vias.iter_mut().for_each(|v| v.classes.retain(|c| c != name)),
            ClassKind::Pad => self
                .footprints
                .iter_mut()
                .for_each(|f| f.pad_classes.iter_mut().for_each(|(_, cs)| cs.retain(|c| c != name))),
            _ => {}
        }
        Ok(())
    }

    /// Adds via `via` (index into `vias`) to the via class `class`.
    pub fn add_via_to_class(&mut self, via: usize, class: &str) -> Res {
        self.object_class_index(ClassKind::Via, class)?;
        let v = self.vias.get_mut(via).ok_or_else(|| format!("No via number {via}"))?;
        if !v.classes.iter().any(|c| c == class) {
            v.classes.push(class.to_string());
        }
        Ok(())
    }

    /// Takes via `via` out of the via class `class`.
    pub fn remove_via_from_class(&mut self, via: usize, class: &str) -> Res {
        let v = self.vias.get_mut(via).ok_or_else(|| format!("No via number {via}"))?;
        v.classes.retain(|c| c != class);
        Ok(())
    }

    /// Adds pad `pad` (pad number) of footprint `fp` (index into `footprints`) to the pad class `class`.
    pub fn add_pad_to_class(&mut self, fp: usize, pad: &str, class: &str) -> Res {
        self.object_class_index(ClassKind::Pad, class)?;
        let f = self.footprints.get_mut(fp).ok_or_else(|| format!("No component number {fp}"))?;
        let idx = match f.pad_classes.iter().position(|(n, _)| n == pad) {
            Some(i) => i,
            None => {
                f.pad_classes.push((pad.to_string(), vec![]));
                f.pad_classes.len() - 1
            }
        };
        let cs = &mut f.pad_classes[idx].1;
        if !cs.iter().any(|c| c == class) {
            cs.push(class.to_string());
        }
        Ok(())
    }

    /// Takes pad `pad` of footprint `fp` out of the pad class `class`.
    pub fn remove_pad_from_class(&mut self, fp: usize, pad: &str, class: &str) -> Res {
        let f = self.footprints.get_mut(fp).ok_or_else(|| format!("No component number {fp}"))?;
        for (_, cs) in f.pad_classes.iter_mut().filter(|(n, _)| n == pad) {
            cs.retain(|c| c != class);
        }
        f.pad_classes.retain(|(_, cs)| !cs.is_empty());
        Ok(())
    }

    /// Puts `layer` into the layer class `class` (a layer class lists its layers).
    pub fn add_layer_to_class(&mut self, layer: Layer, class: &str) -> Res {
        let i = self.object_class_index(ClassKind::Layer, class)?;
        if !self.object_classes[i].layers.contains(&layer) {
            self.object_classes[i].layers.push(layer);
        }
        Ok(())
    }

    /// Takes `layer` out of the layer class `class`.
    pub fn remove_layer_from_class(&mut self, layer: Layer, class: &str) -> Res {
        let i = self.object_class_index(ClassKind::Layer, class)?;
        self.object_classes[i].layers.retain(|l| *l != layer);
        Ok(())
    }

    /// Problems in the class setup, one message each; empty when it is consistent. Checks: rules
    /// scoped to a component class or net class that does not exist, nets whose class does not
    /// exist, and component class members that are not on the board.
    pub fn class_problems(&self) -> Vec<String> {
        let mut out = vec![];
        for r in &self.rules.rules {
            let mut found = vec![];
            leaves(&r.scope, &mut found);
            leaves(&r.scope2, &mut found);
            for s in found {
                match s {
                    Scope::ComponentClass(c) if self.component_class(c).is_none() => {
                        out.push(format!("Rule '{}' is scoped to component class '{c}', which does not exist", r.name));
                    }
                    Scope::NetClass(c) if !self.net_classes.iter().any(|k| &k.name == c) => {
                        out.push(format!("Rule '{}' is scoped to net class '{c}', which does not exist", r.name));
                    }
                    Scope::ViaClass(c) | Scope::PadClass(c) | Scope::LayerClass(c) => {
                        let kind = match s {
                            Scope::ViaClass(_) => ClassKind::Via,
                            Scope::PadClass(_) => ClassKind::Pad,
                            _ => ClassKind::Layer,
                        };
                        if self.object_class_index(kind, c).is_err() {
                            out.push(format!(
                                "Rule '{}' is scoped to {} '{c}', which does not exist",
                                r.name,
                                kind.name().to_lowercase()
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        for n in &self.nets {
            if !self.net_classes.iter().any(|c| c.name == n.class) {
                out.push(format!("Net '{}' is in net class '{}', which does not exist", n.name, n.class));
            }
        }
        for c in &self.component_classes {
            for m in &c.members {
                if !self.footprints.iter().any(|f| &f.designator == m) {
                    out.push(format!("Component class '{}' lists {m}, which is not on the board", c.name));
                }
            }
        }
        out
    }
}

/// The kinds of object class in the Object Class Explorer (Design > Classes), in the tree's order.
/// Net and component classes are stored in the model and their members can be edited; the other
/// kinds show their built-in classes only and are marked "not supported yet".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectClassKind {
    Net,
    Component,
    Layer,
    Pad,
    FromTo,
    DiffPair,
    DesignChannel,
    Polygon,
    Structure,
    XSignal,
}

impl ObjectClassKind {
    pub const ALL: [ObjectClassKind; 10] = [
        Self::Net,
        Self::Component,
        Self::Layer,
        Self::Pad,
        Self::FromTo,
        Self::DiffPair,
        Self::DesignChannel,
        Self::Polygon,
        Self::Structure,
        Self::XSignal,
    ];

    /// The tree heading of the kind.
    pub fn label(self) -> &'static str {
        match self {
            Self::Net => "Net Classes",
            Self::Component => "Component Classes",
            Self::Layer => "Layer Classes",
            Self::Pad => "Pad Classes",
            Self::FromTo => "From To Classes",
            Self::DiffPair => "Differential Pair Classes",
            Self::DesignChannel => "Design Channel Classes",
            Self::Polygon => "Polygon Classes",
            Self::Structure => "Structure Classes",
            Self::XSignal => "xSignal Classes",
        }
    }

    /// The name the MCP tools use for the kind.
    pub fn key(self) -> &'static str {
        match self {
            Self::Net => "net",
            Self::Component => "component",
            Self::Layer => "layer",
            Self::Pad => "pad",
            Self::FromTo => "from_to",
            Self::DiffPair => "diff_pair",
            Self::DesignChannel => "design_channel",
            Self::Polygon => "polygon",
            Self::Structure => "structure",
            Self::XSignal => "xsignal",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == key)
    }

    /// Whether the model stores these classes, so that their members can be edited.
    pub fn supported(self) -> bool {
        matches!(self, Self::Net | Self::Component)
    }

    /// The built-in classes of the kind, in the tree's order. They are named in angle brackets and
    /// are not editable.
    pub fn built_ins(self) -> &'static [&'static str] {
        match self {
            Self::Net => &["<All Nets>"],
            Self::Component => &[
                "<All Components>",
                "<Bottom Side Components>",
                "<Inside Board Components>",
                "<Outside Board Components>",
                "<Top Side Components>",
            ],
            Self::Layer => &["<All Layers>", "<Component Layers>", "<Electrical Layers>", "<Signal Layers>"],
            Self::Pad => &["<All Pads>"],
            Self::FromTo => &["<All From-Tos>"],
            _ => &[],
        }
    }
}

/// A class of a draft: the name it has on the board (`from`, None when it is new) and its values.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftClass<T> {
    pub from: Option<String>,
    pub value: T,
}

/// A net of a draft and the net class it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftNet {
    pub id: NetId,
    pub name: String,
    pub class: String,
}

/// A working copy of the board's class setup. The Object Class Explorer edits this copy, and
/// `Pcb::apply_class_draft` writes it back in one step, or not at all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClassDraft {
    pub net_classes: Vec<DraftClass<NetClass>>,
    pub nets: Vec<DraftNet>,
    pub component_classes: Vec<DraftClass<ComponentClass>>,
    /// Designators of the placed footprints, in board order.
    pub designators: Vec<String>,
    /// The designators of the footprints on the bottom side.
    pub bottom: Vec<String>,
}

/// Error text for a name that is empty or listed twice.
fn unique_names<'a>(names: impl Iterator<Item = &'a str>, what: &str) -> Res {
    let mut seen: Vec<&str> = vec![];
    for n in names {
        if n.trim().is_empty() {
            return Err(format!("A {what} needs a name"));
        }
        if seen.contains(&n) {
            return Err(format!("A {what} called {n} is listed twice"));
        }
        seen.push(n);
    }
    Ok(())
}

/// A name that no class can have, used while classes are renamed in two steps.
fn temp_class_name(i: usize) -> String {
    format!("\u{1}class {i}")
}

impl ClassDraft {
    /// A draft of the board's classes, nets and placed designators. Nets whose class is missing
    /// count as Default, the class they fall back to.
    pub fn from_pcb(p: &Pcb) -> ClassDraft {
        ClassDraft {
            net_classes: p
                .net_classes
                .iter()
                .map(|c| DraftClass {
                    from: Some(c.name.clone()),
                    value: c.clone(),
                })
                .collect(),
            nets: p
                .nets
                .iter()
                .map(|n| {
                    let known = p.net_classes.iter().any(|c| c.name == n.class);
                    let class = if known { n.class.clone() } else { NetClass::DEFAULT.to_string() };
                    DraftNet {
                        id: n.id,
                        name: n.name.clone(),
                        class,
                    }
                })
                .collect(),
            component_classes: p
                .component_classes
                .iter()
                .map(|c| DraftClass {
                    from: Some(c.name.clone()),
                    value: c.clone(),
                })
                .collect(),
            designators: p.footprints.iter().map(|f| f.designator.clone()).collect(),
            bottom: p.footprints.iter().filter(|f| f.bottom).map(|f| f.designator.clone()).collect(),
        }
    }

    /// The names of the editable classes of `kind` (none for kinds the model does not store).
    pub fn class_names(&self, kind: ObjectClassKind) -> Vec<&str> {
        match kind {
            ObjectClassKind::Net => self.net_classes.iter().map(|c| c.value.name.as_str()).collect(),
            ObjectClassKind::Component => self.component_classes.iter().map(|c| c.value.name.as_str()).collect(),
            _ => vec![],
        }
    }

    /// Every candidate of `kind` that can be a member: net names or designators.
    pub fn items(&self, kind: ObjectClassKind) -> Vec<String> {
        match kind {
            ObjectClassKind::Net => self.nets.iter().map(|n| n.name.clone()).collect(),
            ObjectClassKind::Component => self.designators.clone(),
            _ => vec![],
        }
    }

    /// The members of class `class`: net names or designators. A built-in class gives the members
    /// the board computes for it (`<All Nets>`, `<All Components>`, the two side classes); the
    /// inside and outside classes and the kinds the model does not store give None.
    pub fn members(&self, kind: ObjectClassKind, class: &str) -> Option<Vec<String>> {
        match kind {
            ObjectClassKind::Net => {
                if class == "<All Nets>" {
                    return Some(self.items(kind));
                }
                self.net_classes
                    .iter()
                    .any(|c| c.value.name == class)
                    .then(|| self.nets.iter().filter(|n| n.class == class).map(|n| n.name.clone()).collect())
            }
            ObjectClassKind::Component => {
                let on_bottom = |d: &str| self.bottom.iter().any(|b| b == d);
                match class {
                    "<All Components>" => Some(self.designators.clone()),
                    "<Top Side Components>" => Some(self.designators.iter().filter(|d| !on_bottom(d)).cloned().collect()),
                    "<Bottom Side Components>" => Some(self.designators.iter().filter(|d| on_bottom(d)).cloned().collect()),
                    "<Inside Board Components>" | "<Outside Board Components>" => None,
                    _ => self.component_classes.iter().find(|c| c.value.name == class).map(|c| c.value.members.clone()),
                }
            }
            _ => None,
        }
    }

    /// Whether `class` of `kind` is one of the built-in classes.
    pub fn is_built_in(kind: ObjectClassKind, class: &str) -> bool {
        kind.built_ins().contains(&class)
    }

    /// Fails for built-in classes and for kinds that are not supported, which cannot be edited.
    fn check_editable(&self, kind: ObjectClassKind, class: &str) -> Res {
        if !kind.supported() {
            return Err(format!("{} are not supported yet", kind.label()));
        }
        if Self::is_built_in(kind, class) {
            return Err(format!("{class} is a built-in class and cannot be edited"));
        }
        if !self.class_names(kind).contains(&class) {
            return Err(format!("No class called {class}"));
        }
        Ok(())
    }

    /// Replaces the members of an editable class. A net listed here joins the class; a net that
    /// leaves a class falls back to Default, and a net can leave Default only by joining another
    /// class. Designators must be on the board.
    pub fn set_members(&mut self, kind: ObjectClassKind, class: &str, members: &[String]) -> Res {
        self.check_editable(kind, class)?;
        let mut unique: Vec<String> = vec![];
        for m in members.iter().map(|m| m.trim()).filter(|m| !m.is_empty()) {
            if !unique.iter().any(|u| u == m) {
                unique.push(m.to_string());
            }
        }
        match kind {
            ObjectClassKind::Net => {
                for m in &unique {
                    if !self.nets.iter().any(|n| n.name == *m) {
                        return Err(format!("No net called {m}"));
                    }
                }
                // Nets in Default that the list leaves out would have nowhere to go.
                let stays: Vec<&str> = if class == NetClass::DEFAULT {
                    self.nets
                        .iter()
                        .filter(|n| n.class == NetClass::DEFAULT && !unique.contains(&n.name))
                        .map(|n| n.name.as_str())
                        .collect()
                } else {
                    vec![]
                };
                if !stays.is_empty() {
                    return Err(format!("{} can only leave Default by joining another net class", stays.join(", ")));
                }
                for n in &mut self.nets {
                    if unique.contains(&n.name) {
                        n.class = class.to_string();
                    } else if n.class == class {
                        n.class = NetClass::DEFAULT.to_string();
                    }
                }
            }
            ObjectClassKind::Component => {
                for m in &unique {
                    if !self.designators.contains(m) {
                        return Err(format!("Not on the board: {m}"));
                    }
                }
                if let Some(c) = self.component_classes.iter_mut().find(|c| c.value.name == class) {
                    c.value.members = unique;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Adds names to a class; the other members stay.
    pub fn add_members(&mut self, kind: ObjectClassKind, class: &str, names: &[String]) -> Res {
        self.check_editable(kind, class)?;
        let mut all = self.members(kind, class).unwrap_or_default();
        for n in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
            if !all.iter().any(|m| m == n) {
                all.push(n.to_string());
            }
        }
        self.set_members(kind, class, &all)
    }

    /// Takes names out of a class. Nets leave a net class for Default.
    pub fn remove_members(&mut self, kind: ObjectClassKind, class: &str, names: &[String]) -> Res {
        self.check_editable(kind, class)?;
        let mut all = self.members(kind, class).unwrap_or_default();
        all.retain(|m| !names.iter().any(|n| n.trim() == m.as_str()));
        self.set_members(kind, class, &all)
    }

    /// A name for a new class of `kind`, `base` or `base 2`, `base 3`, ... when that is taken.
    pub fn unused_name(&self, kind: ObjectClassKind, base: &str) -> String {
        let taken = self.class_names(kind);
        let mut name = base.to_string();
        let mut n = 2;
        while taken.contains(&name.as_str()) || kind.built_ins().contains(&name.as_str()) {
            name = format!("{base} {n}");
            n += 1;
        }
        name
    }

    /// Adds an empty class with the default values (net classes) and returns its name.
    pub fn add_class(&mut self, kind: ObjectClassKind, name: &str) -> Res<String> {
        let name = clean_name(name, "class")?;
        if !kind.supported() {
            return Err(format!("{} are not supported yet", kind.label()));
        }
        if self.class_names(kind).contains(&name.as_str()) {
            return Err(format!("A class called {name} already exists"));
        }
        match kind {
            ObjectClassKind::Net => {
                let value = NetClass {
                    name: name.clone(),
                    ..NetClass::default_class()
                };
                self.net_classes.push(DraftClass { from: None, value });
            }
            _ => {
                let value = ComponentClass {
                    name: name.clone(),
                    members: vec![],
                };
                self.component_classes.push(DraftClass { from: None, value });
            }
        }
        Ok(name)
    }

    /// Renames an editable class. The Default net class keeps its name.
    pub fn rename_class(&mut self, kind: ObjectClassKind, old: &str, new: &str) -> Res {
        self.check_editable(kind, old)?;
        if kind == ObjectClassKind::Net && old == NetClass::DEFAULT {
            return Err(format!("The {} net class cannot be renamed", NetClass::DEFAULT));
        }
        let new = clean_name(new, "class")?;
        if new != old && self.class_names(kind).contains(&new.as_str()) {
            return Err(format!("A class called {new} already exists"));
        }
        match kind {
            ObjectClassKind::Net => {
                if let Some(c) = self.net_classes.iter_mut().find(|c| c.value.name == old) {
                    c.value.name = new.clone();
                }
                for n in &mut self.nets {
                    if n.class == old {
                        n.class = new.clone();
                    }
                }
            }
            _ => {
                if let Some(c) = self.component_classes.iter_mut().find(|c| c.value.name == old) {
                    c.value.name = new;
                }
            }
        }
        Ok(())
    }

    /// Removes an editable class. Its nets fall back to Default; the Default net class stays.
    pub fn remove_class(&mut self, kind: ObjectClassKind, name: &str) -> Res {
        self.check_editable(kind, name)?;
        match kind {
            ObjectClassKind::Net => {
                if name == NetClass::DEFAULT {
                    return Err(format!("The {} net class cannot be removed", NetClass::DEFAULT));
                }
                self.net_classes.retain(|c| c.value.name != name);
                for n in &mut self.nets {
                    if n.class == name {
                        n.class = NetClass::DEFAULT.to_string();
                    }
                }
            }
            _ => self.component_classes.retain(|c| c.value.name != name),
        }
        Ok(())
    }
}

impl Pcb {
    /// Writes a draft of the class setup to the board: classes the draft dropped are removed, the
    /// renamed ones take their new names (the rule scopes follow, as with the single renames), the
    /// added ones are created, and every class gets the draft's values and members. Nothing changes
    /// when the draft cannot be applied.
    pub fn apply_class_draft(&mut self, d: &ClassDraft) -> Res {
        let mut next = self.clone();
        next.apply_draft_in_place(d)?;
        *self = next;
        Ok(())
    }

    fn apply_draft_in_place(&mut self, d: &ClassDraft) -> Res {
        unique_names(d.net_classes.iter().map(|r| r.value.name.as_str()), "net class")?;
        unique_names(d.component_classes.iter().map(|r| r.value.name.as_str()), "component class")?;

        // 1. Classes the draft no longer has (a row keeps the name it had on the board in `from`).
        let kept: Vec<&str> = d.net_classes.iter().filter_map(|r| r.from.as_deref()).collect();
        for name in self.net_classes.iter().map(|c| c.name.clone()).collect::<Vec<_>>() {
            if !kept.contains(&name.as_str()) {
                self.remove_net_class(&name)?;
            }
        }
        let kept: Vec<&str> = d.component_classes.iter().filter_map(|r| r.from.as_deref()).collect();
        for name in self.component_classes.iter().map(|c| c.name.clone()).collect::<Vec<_>>() {
            if !kept.contains(&name.as_str()) {
                self.remove_component_class(&name)?;
            }
        }

        // 2. Renames, in two steps through temporary names so that swapped names cannot clash.
        let renamed = |rows: &[(Option<String>, String)]| -> Vec<(usize, String, String)> {
            rows.iter()
                .enumerate()
                .filter_map(|(i, (from, to))| match from {
                    Some(f) if f != to => Some((i, f.clone(), to.clone())),
                    _ => None,
                })
                .collect()
        };
        let net_rows: Vec<(Option<String>, String)> = d.net_classes.iter().map(|r| (r.from.clone(), r.value.name.clone())).collect();
        let comp_rows: Vec<(Option<String>, String)> = d.component_classes.iter().map(|r| (r.from.clone(), r.value.name.clone())).collect();
        let net_renames = renamed(&net_rows);
        for (i, from, _) in &net_renames {
            self.rename_net_class(from, &temp_class_name(*i))?;
        }
        for (i, _, to) in &net_renames {
            self.rename_net_class(&temp_class_name(*i), to)?;
        }
        let comp_renames = renamed(&comp_rows);
        for (i, from, _) in &comp_renames {
            self.rename_component_class(from, &temp_class_name(*i))?;
        }
        for (i, _, to) in &comp_renames {
            self.rename_component_class(&temp_class_name(*i), to)?;
        }

        // 3. Added classes, then the values of the net classes.
        for r in &d.net_classes {
            if r.from.is_none() {
                if self.net_classes.iter().any(|c| c.name == r.value.name) {
                    return Err(format!("A net class called {} already exists", r.value.name));
                }
                self.net_classes.push(r.value.clone());
            } else {
                let c = self
                    .net_classes
                    .iter_mut()
                    .find(|c| c.name == r.value.name)
                    .ok_or_else(|| format!("No net class called {}", r.value.name))?;
                *c = r.value.clone();
            }
        }
        for r in &d.component_classes {
            if r.from.is_none() {
                self.add_component_class(&r.value.name)?;
            }
        }

        // 4. Members of the component classes (designators must be on the board).
        for r in &d.component_classes {
            self.set_class_members(&r.value.name, &r.value.members)?;
        }

        // 5. The net class of each net.
        for n in &d.nets {
            if !self.net_classes.iter().any(|c| c.name == n.class) {
                return Err(format!("No net class called {}", n.class));
            }
            let net = self.nets.iter_mut().find(|x| x.id == n.id).ok_or_else(|| format!("No net called {}", n.name))?;
            net.class = n.class.clone();
        }
        Ok(())
    }

    /// The members of class `class` of `kind` on this board (net names or designators); see
    /// `ClassDraft::members`.
    pub fn object_class_members(&self, kind: ObjectClassKind, class: &str) -> Option<Vec<String>> {
        ClassDraft::from_pcb(self).members(kind, class)
    }
}

#[cfg(test)]
mod draft_tests {
    use super::*;
    use crate::model::{Footprint, Rule, RuleKind};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn place(pcb: &mut Pcb, uid: u64, designator: &str, bottom: bool) {
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid,
            footprint: "C_TEST".into(),
            designator: designator.into(),
            comment: String::new(),
            pos: [mm(10.0), mm(10.0)],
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
        });
    }

    /// Nets GND, VCC and SDA; R1 on top, R2 on the bottom; no classes but Default.
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_net_classes();
        place(&mut pcb, 11, "R1", false);
        place(&mut pcb, 12, "R2", true);
        pcb.add_net("GND", NetClass::DEFAULT);
        pcb.add_net("VCC", NetClass::DEFAULT);
        pcb.add_net("SDA", NetClass::DEFAULT);
        pcb
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn add_net_class(pcb: &mut Pcb, name: &str) {
        pcb.net_classes.push(NetClass {
            name: name.into(),
            ..NetClass::default_class()
        });
    }

    #[test]
    fn kinds_have_keys_and_only_two_are_supported() {
        assert_eq!(ObjectClassKind::ALL.len(), 10);
        for k in ObjectClassKind::ALL {
            assert_eq!(ObjectClassKind::from_key(k.key()), Some(k));
        }
        assert!(ObjectClassKind::from_key("nope").is_none());
        let supported: Vec<_> = ObjectClassKind::ALL.iter().filter(|k| k.supported()).collect();
        assert_eq!(supported, vec![&ObjectClassKind::Net, &ObjectClassKind::Component]);
    }

    #[test]
    fn members_move_between_net_classes() {
        let mut pcb = board();
        let mut d = ClassDraft::from_pcb(&pcb);
        d.add_class(ObjectClassKind::Net, "Power").unwrap();
        d.add_members(ObjectClassKind::Net, "Power", &names(&["VCC", "GND"])).unwrap();
        // Members come in board order (GND, VCC, SDA), not in the order they were added.
        assert_eq!(d.members(ObjectClassKind::Net, "Power").unwrap(), names(&["GND", "VCC"]));
        assert_eq!(d.members(ObjectClassKind::Net, "Default").unwrap(), names(&["SDA"]));
        // Taking a net out of Power gives it back to Default.
        d.remove_members(ObjectClassKind::Net, "Power", &names(&["GND"])).unwrap();
        assert_eq!(d.members(ObjectClassKind::Net, "Default").unwrap(), names(&["GND", "SDA"]));
        // A net cannot leave Default on its own, and unknown nets are refused.
        assert!(d.remove_members(ObjectClassKind::Net, "Default", &names(&["SDA"])).is_err());
        assert!(d.set_members(ObjectClassKind::Net, "Power", &names(&["NOPE"])).is_err());
        // Nothing was applied yet.
        pcb.apply_class_draft(&d).unwrap();
        assert_eq!(pcb.net_by_name("VCC").map(|id| pcb.net(id).unwrap().class.clone()).as_deref(), Some("Power"));
        assert_eq!(pcb.net_by_name("GND").map(|id| pcb.net(id).unwrap().class.clone()).as_deref(), Some("Default"));
    }

    #[test]
    fn built_in_classes_are_listed_but_not_edited() {
        let pcb = board();
        let d = ClassDraft::from_pcb(&pcb);
        assert_eq!(d.members(ObjectClassKind::Net, "<All Nets>").unwrap().len(), 3);
        assert_eq!(d.members(ObjectClassKind::Component, "<Top Side Components>").unwrap(), names(&["R1"]));
        assert_eq!(d.members(ObjectClassKind::Component, "<Bottom Side Components>").unwrap(), names(&["R2"]));
        assert!(d.members(ObjectClassKind::Component, "<Inside Board Components>").is_none());
        let mut d = d;
        assert!(d.add_members(ObjectClassKind::Net, "<All Nets>", &names(&["GND"])).is_err());
        assert!(d.rename_class(ObjectClassKind::Net, "<All Nets>", "x").is_err());
        assert!(d.add_class(ObjectClassKind::Layer, "L").is_err(), "kinds the model does not store");
    }

    #[test]
    fn rename_follows_rule_scopes_and_default_stays() {
        let mut pcb = board();
        add_net_class(&mut pcb, "Power");
        pcb.rules
            .add(Rule {
                name: "Power clearance".into(),
                enabled: true,
                priority: 1,
                scope: Scope::NetClass("Power".into()),
                scope2: Scope::All,
                kind: RuleKind::Clearance { min: mm(0.4) },
            })
            .unwrap();
        let mut d = ClassDraft::from_pcb(&pcb);
        d.rename_class(ObjectClassKind::Net, "Power", "Supply").unwrap();
        assert!(d.rename_class(ObjectClassKind::Net, "Default", "Other").is_err());
        assert!(d.rename_class(ObjectClassKind::Net, "Supply", "Default").is_err(), "no clash with Default");
        pcb.apply_class_draft(&d).unwrap();
        assert!(pcb.net_classes.iter().any(|c| c.name == "Supply"));
        assert!(!pcb.net_classes.iter().any(|c| c.name == "Power"));
        assert_eq!(pcb.rules.get("Power clearance").unwrap().scope, Scope::NetClass("Supply".into()));
        assert!(pcb.class_problems().is_empty(), "{:?}", pcb.class_problems());
    }

    #[test]
    fn swapped_names_apply_in_two_steps() {
        let mut pcb = board();
        add_net_class(&mut pcb, "A");
        add_net_class(&mut pcb, "B");
        let mut d = ClassDraft::from_pcb(&pcb);
        assert!(d.rename_class(ObjectClassKind::Net, "A", "B").is_err(), "a clash is refused");
        // Rename through a free name in the draft, then swap by hand on the draft rows.
        d.net_classes.iter_mut().find(|c| c.value.name == "A").unwrap().value.name = "tmp".into();
        d.net_classes.iter_mut().find(|c| c.value.name == "B").unwrap().value.name = "A".into();
        d.net_classes.iter_mut().find(|c| c.value.name == "tmp").unwrap().value.name = "B".into();
        pcb.apply_class_draft(&d).unwrap();
        assert!(pcb.net_classes.iter().any(|c| c.name == "A" && c.name != "B"));
        assert_eq!(pcb.net_classes.iter().filter(|c| c.name == "A" || c.name == "B").count(), 2);
    }

    #[test]
    fn delete_drops_members_to_default_and_keeps_rules() {
        let mut pcb = board();
        add_net_class(&mut pcb, "Power");
        pcb.add_net_to_class("VCC", "Power").unwrap();
        pcb.rules
            .add(Rule {
                name: "Power clearance".into(),
                enabled: true,
                priority: 1,
                scope: Scope::NetClass("Power".into()),
                scope2: Scope::All,
                kind: RuleKind::Clearance { min: mm(0.4) },
            })
            .unwrap();
        let mut d = ClassDraft::from_pcb(&pcb);
        d.remove_class(ObjectClassKind::Net, "Power").unwrap();
        assert!(d.remove_class(ObjectClassKind::Net, "Default").is_err());
        pcb.apply_class_draft(&d).unwrap();
        assert!(pcb.net_classes.iter().all(|c| c.name != "Power"));
        assert_eq!(pcb.net_by_name("VCC").map(|id| pcb.net(id).unwrap().class.clone()).as_deref(), Some("Default"));
        assert!(pcb.rules.get("Power clearance").is_some(), "the rule stays, reported by class_problems");
        assert!(pcb.class_problems().iter().any(|p| p.contains("'Power'")));
    }

    #[test]
    fn component_members_and_classes_round_trip() {
        let mut pcb = board();
        let mut d = ClassDraft::from_pcb(&pcb);
        d.add_class(ObjectClassKind::Component, "Power").unwrap();
        d.add_members(ObjectClassKind::Component, "Power", &names(&["R1", "R2", "R1"])).unwrap();
        assert!(d.add_members(ObjectClassKind::Component, "Power", &names(&["R9"])).is_err());
        d.remove_members(ObjectClassKind::Component, "Power", &names(&["R2"])).unwrap();
        assert_eq!(d.members(ObjectClassKind::Component, "Power").unwrap(), names(&["R1"]));
        pcb.apply_class_draft(&d).unwrap();
        assert_eq!(pcb.component_class("Power").unwrap().members, names(&["R1"]));
        assert_eq!(pcb.object_class_members(ObjectClassKind::Component, "Power").unwrap(), names(&["R1"]));

        // Deleting the class from the draft removes it from the board.
        let mut d = ClassDraft::from_pcb(&pcb);
        d.remove_class(ObjectClassKind::Component, "Power").unwrap();
        pcb.apply_class_draft(&d).unwrap();
        assert!(pcb.component_class("Power").is_none());
    }

    #[test]
    fn failed_apply_changes_nothing() {
        let mut pcb = board();
        let before = pcb.clone();
        let mut d = ClassDraft::from_pcb(&pcb);
        d.add_class(ObjectClassKind::Net, "Good").unwrap();
        d.nets[0].class = "Missing".into();
        assert!(pcb.apply_class_draft(&d).is_err());
        assert_eq!(pcb.net_classes, before.net_classes);
        assert_eq!(pcb.nets, before.nets);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BoardItem, FootprintDef, Layer, PadDef, PadLayers, PadShape, Rule, RuleKind};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pad(number: &str) -> PadDef {
        PadDef {
            number: number.into(),
            pos: [Nm(0), Nm(0)],
            size: [mm(0.6), mm(0.6)],
            shape: PadShape::Rect,
            hole: Nm(0),
            layers: PadLayers::Top,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: mm(0.05),
            ..Default::default()
        }
    }

    /// Footprint definition "C_TEST" with one pad and the given courtyard in mm.
    fn def(x0: f64, y0: f64, x1: f64, y1: f64) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: "C_TEST".into(),
            description: String::new(),
            prefix: "C".into(),
            pads: vec![pad("1")],
            graphics: vec![],
            courtyard: [[mm(x0), mm(y0)], [mm(x1), mm(y1)]],
            npth: vec![],
            bodies: vec![],
            show_designator: true,
            ..Default::default()
        }
    }

    fn place(pcb: &mut Pcb, uid: u64, designator: &str, x: f64, y: f64, rot: f32, bottom: bool) {
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid,
            footprint: "C_TEST".into(),
            designator: designator.into(),
            comment: String::new(),
            pos: [mm(x), mm(y)],
            rot_deg: rot,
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
        });
    }

    /// Three placed parts: R1 and R2 at 2 mm courtyards, R3 far away; no classes yet.
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_net_classes();
        pcb.fp_defs.insert("C_TEST".into(), def(-1.0, -1.0, 1.0, 1.0));
        place(&mut pcb, 11, "R1", 10.0, 10.0, 0.0, false);
        place(&mut pcb, 12, "R2", 20.0, 10.0, 0.0, false);
        place(&mut pcb, 13, "R3", 40.0, 40.0, 0.0, false);
        pcb
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn component_class_crud() {
        let mut pcb = board();
        pcb.add_component_class("Power").unwrap();
        assert!(pcb.add_component_class("Power").is_err(), "names are unique");
        assert!(pcb.add_component_class("  ").is_err(), "names are not empty");
        assert_eq!(pcb.add_to_class("Power", &names(&["R1", "R2"])).unwrap(), 2);
        assert_eq!(pcb.add_to_class("Power", &names(&["R1"])).unwrap(), 0, "no duplicates");
        assert!(pcb.add_to_class("Power", &names(&["R9"])).is_err(), "designators must be on the board");
        assert!(pcb.add_to_class("Nope", &names(&["R1"])).is_err());
        assert_eq!(pcb.classes_of("R1"), vec!["Power"]);
        assert!(pcb.classes_of("R3").is_empty());
        assert_eq!(pcb.remove_from_class("Power", &names(&["R2", "R3"])).unwrap(), 1);
        pcb.set_class_members("Power", &names(&["R3", "R3"])).unwrap();
        assert_eq!(pcb.component_class("Power").unwrap().members, names(&["R3"]));
        pcb.remove_component_class("Power").unwrap();
        assert!(pcb.component_classes.is_empty());
        assert!(pcb.remove_component_class("Power").is_err());
    }

    #[test]
    fn renaming_a_class_rewrites_rule_scopes() {
        let mut pcb = board();
        pcb.add_component_class("Power").unwrap();
        pcb.rules
            .add(Rule {
                name: "Power gap".into(),
                enabled: true,
                priority: 1,
                scope: Scope::And(vec![Scope::ComponentClass("Power".into()), Scope::Layer(Layer::Top)]),
                scope2: Scope::ComponentClass("Power".into()),
                kind: RuleKind::Clearance { min: mm(0.5) },
            })
            .unwrap();
        pcb.rename_component_class("Power", "Supply").unwrap();
        assert!(pcb.component_class("Power").is_none());
        assert!(pcb.component_class("Supply").is_some());
        let r = pcb.rules.get("Power gap").unwrap();
        assert_eq!(r.scope, Scope::And(vec![Scope::ComponentClass("Supply".into()), Scope::Layer(Layer::Top)]));
        assert_eq!(r.scope2, Scope::ComponentClass("Supply".into()));
        pcb.add_component_class("Logic").unwrap();
        assert!(pcb.rename_component_class("Supply", "Logic").is_err());
        assert!(pcb.class_problems().is_empty());
    }

    #[test]
    fn rename_member_follows_a_designator_change() {
        let mut pcb = board();
        pcb.add_component_class("Power").unwrap();
        pcb.add_to_class("Power", &names(&["R1"])).unwrap();
        pcb.rules
            .add(Rule {
                name: "R1 gap".into(),
                enabled: true,
                priority: 1,
                scope: Scope::Component("R1".into()),
                scope2: Scope::All,
                kind: RuleKind::Clearance { min: mm(0.5) },
            })
            .unwrap();
        pcb.rename_member("R1", "R7");
        assert_eq!(pcb.component_class("Power").unwrap().members, names(&["R7"]));
        assert_eq!(pcb.rules.get("R1 gap").unwrap().scope, Scope::Component("R7".into()));
    }

    #[test]
    fn net_classes_add_rename_and_remove() {
        let mut pcb = board();
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        pcb.net_classes.push(NetClass {
            name: "Power".into(),
            ..NetClass::default_class()
        });
        pcb.add_net_to_class("VCC", "Power").unwrap();
        assert!(pcb.add_net_to_class("VCC", "Nope").is_err());
        assert!(pcb.add_net_to_class("NOPE", "Power").is_err());
        assert_eq!(pcb.net_class_members("Power"), vec![vcc]);
        assert_eq!(pcb.net_class_members(NetClass::DEFAULT), vec![gnd]);

        pcb.rules
            .add(Rule {
                name: "Power width".into(),
                enabled: true,
                priority: 1,
                scope: Scope::NetClass("Power".into()),
                scope2: Scope::All,
                kind: RuleKind::Clearance { min: mm(0.3) },
            })
            .unwrap();
        pcb.rename_net_class("Power", "Supply").unwrap();
        assert_eq!(pcb.net(vcc).unwrap().class, "Supply");
        assert_eq!(pcb.rules.get("Power width").unwrap().scope, Scope::NetClass("Supply".into()));
        assert!(pcb.rename_net_class(NetClass::DEFAULT, "Other").is_err());

        pcb.remove_net_class("Supply").unwrap();
        assert_eq!(pcb.net(vcc).unwrap().class, NetClass::DEFAULT, "nets fall back to Default");
        assert!(pcb.remove_net_class(NetClass::DEFAULT).is_err());
        assert!(pcb.remove_net_class("Supply").is_err());
        assert_eq!(pcb.class_problems().len(), 1, "the rule now names a missing class");
    }

    #[test]
    fn room_from_class_is_the_courtyard_bbox_plus_margin() {
        let mut pcb = board();
        pcb.add_component_class("Power").unwrap();
        pcb.add_to_class("Power", &names(&["R1", "R2"])).unwrap();
        let i = pcb.room_from_class("Power", 0.5).unwrap();
        let room = &pcb.rooms[i];
        assert_eq!(room.name, "Power");
        assert!(!room.bottom);
        assert_eq!(room.components, vec![11, 12]);
        let xs: Vec<f64> = room.outline.iter().map(|p| p[0].mm64()).collect();
        let ys: Vec<f64> = room.outline.iter().map(|p| p[1].mm64()).collect();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(close(xs.iter().cloned().fold(f64::INFINITY, f64::min), 8.5));
        assert!(close(xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max), 21.5));
        assert!(close(ys.iter().cloned().fold(f64::INFINITY, f64::min), 8.5));
        assert!(close(ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max), 11.5));
        assert_eq!(pcb.room_from_class("Power", 0.5).unwrap(), i + 1, "a second room gets a new name");
        assert_eq!(pcb.rooms[i + 1].name, "Power 2");
        assert!(pcb.room_from_class("Power", -1.0).is_err());
    }

    #[test]
    fn room_bbox_follows_rotation_and_side() {
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert("C_TEST".into(), def(0.0, 0.0, 2.0, 1.0));
        place(&mut pcb, 5, "C1", 0.0, 0.0, 90.0, false);
        pcb.add_component_class("Edge").unwrap();
        pcb.add_to_class("Edge", &names(&["C1"])).unwrap();
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        let range = |room: &Room, k: usize| {
            let v: Vec<f64> = room.outline.iter().map(|p| p[k].mm64()).collect();
            (
                v.iter().cloned().fold(f64::INFINITY, f64::min),
                v.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
            )
        };
        // Rotated 90 degrees, the 2 x 1 courtyard covers x in [-1, 0] and y in [0, 2].
        let i = pcb.room_from_class("Edge", 0.0).unwrap();
        assert!(!pcb.rooms[i].bottom);
        let (x0, x1) = range(&pcb.rooms[i], 0);
        let (y0, y1) = range(&pcb.rooms[i], 1);
        assert!(close(x0, -1.0) && close(x1, 0.0), "x {x0}..{x1}");
        assert!(close(y0, 0.0) && close(y1, 2.0), "y {y0}..{y1}");

        // On the bottom side x is mirrored before the rotation: y covers [-2, 0] instead.
        pcb.footprints[0].bottom = true;
        let j = pcb.room_from_class("Edge", 0.0).unwrap();
        assert!(pcb.rooms[j].bottom);
        assert_eq!(pcb.rooms[j].name, "Edge 2");
        let (x0, x1) = range(&pcb.rooms[j], 0);
        let (y0, y1) = range(&pcb.rooms[j], 1);
        assert!(close(x0, -1.0) && close(x1, 0.0), "x {x0}..{x1}");
        assert!(close(y0, -2.0) && close(y1, 0.0), "y {y0}..{y1}");
    }

    #[test]
    fn room_needs_placed_members_with_uids() {
        let mut pcb = board();
        pcb.add_component_class("Empty").unwrap();
        assert!(pcb.room_from_class("Empty", 0.5).is_err());
        pcb.footprints[0].uid = 0;
        pcb.add_component_class("Lost").unwrap();
        pcb.add_to_class("Lost", &names(&["R1"])).unwrap();
        assert!(pcb.room_from_class("Lost", 0.5).is_err());
        assert!(pcb.rooms.is_empty());
    }

    #[test]
    fn item_props_carry_the_component_classes_of_pads() {
        let mut pcb = board();
        pcb.add_component_class("Power").unwrap();
        pcb.add_to_class("Power", &names(&["R1"])).unwrap();
        let r1 = pcb.item_props(BoardItem::Pad { fp: 0, pad: 0 });
        assert_eq!(r1.component_classes, names(&["Power"]));
        assert!(pcb.item_props(BoardItem::Pad { fp: 1, pad: 0 }).component_classes.is_empty());
    }

    #[test]
    fn class_scoped_clearance_applies_to_members_only() {
        let mut pcb = board();
        pcb.add_component_class("Power").unwrap();
        pcb.add_to_class("Power", &names(&["R1"])).unwrap();
        pcb.rules
            .add(Rule {
                name: "Power clearance".into(),
                enabled: true,
                priority: 1,
                scope: Scope::ComponentClass("Power".into()),
                scope2: Scope::All,
                kind: RuleKind::Clearance { min: mm(0.5) },
            })
            .unwrap();
        let pad = |pcb: &Pcb, fp| pcb.item_props(BoardItem::Pad { fp, pad: 0 });
        // Member against a non-member: the class rule applies.
        assert_eq!(pcb.rules.clearance(&pad(&pcb, 0), &pad(&pcb, 1)), mm(0.5));
        // Two non-members: the default clearance.
        assert_eq!(pcb.rules.clearance(&pad(&pcb, 1), &pad(&pcb, 2)), mm(0.2));
    }

    #[test]
    fn class_problems_report_missing_classes_and_members() {
        let mut pcb = board();
        pcb.rules
            .add(Rule {
                name: "Ghost".into(),
                enabled: true,
                priority: 1,
                scope: Scope::ComponentClass("Gone".into()),
                scope2: Scope::NetClass("Missing".into()),
                kind: RuleKind::Clearance { min: mm(0.5) },
            })
            .unwrap();
        pcb.add_net("GND", NetClass::DEFAULT);
        pcb.nets[0].class = "Lost".into();
        pcb.add_component_class("Power").unwrap();
        pcb.component_classes[0].members.push("R9".into());
        let problems = pcb.class_problems();
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("component class 'Gone'")));
        assert!(problems.iter().any(|p| p.contains("net class 'Missing'")));
        assert!(problems.iter().any(|p| p.contains("'GND'")));
        assert!(problems.iter().any(|p| p.contains("R9")));
    }

    #[test]
    fn class_fields_round_trip_through_json() {
        let mut pcb = board();
        pcb.add_component_class("Power").unwrap();
        pcb.add_to_class("Power", &names(&["R1", "R3"])).unwrap();
        pcb.net_classes.push(NetClass {
            name: "Power".into(),
            ..NetClass::default_class()
        });
        pcb.add_net("VCC", "Power");
        let back: Pcb = serde_json::from_str(&serde_json::to_string(&pcb).unwrap()).unwrap();
        assert_eq!(back.component_classes, pcb.component_classes);
        assert_eq!(back.nets, pcb.nets);
        assert_eq!(back.net_classes, pcb.net_classes);

        let mut v = serde_json::to_value(&pcb).unwrap();
        v.as_object_mut().unwrap().remove("component_classes");
        let old: Pcb = serde_json::from_value(v).unwrap();
        assert!(old.component_classes.is_empty(), "boards saved before classes load empty");
    }
}

#[cfg(test)]
mod object_class_tests {
    use super::*;
    use crate::model::{BoardItem, ClassKind, FootprintDef, ObjectProps, PadDef, PadLayers, PadShape, Rule, RuleKind, Via};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// A board with net GND (Default) and HV_IN in "Power" and "HighVoltage", one via on HV_IN and
    /// footprint R1 whose pad "1" is on the top copper.
    fn board() -> Pcb {
        let mut p = Pcb::default();
        for c in ["Power", "HighVoltage"] {
            p.net_classes.push(NetClass {
                name: c.into(),
                ..NetClass::default_class()
            });
        }
        let hv = p.add_net("HV_IN", "Power");
        p.nets.iter_mut().find(|n| n.id == hv).unwrap().classes.push("HighVoltage".into());
        p.vias.push(Via {
            pos: [Nm(0), Nm(0)],
            dia: mm(0.6),
            hole: mm(0.3),
            net: hv,
            ..Default::default()
        });
        let pad = PadDef {
            number: "1".into(),
            pos: [Nm(0), Nm(0)],
            size: [mm(0.6), mm(0.6)],
            shape: PadShape::Rect,
            hole: Nm(0),
            layers: PadLayers::Top,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: mm(0.05),
            ..Default::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "C_TEST".into(),
            description: String::new(),
            prefix: "C".into(),
            pads: vec![pad],
            graphics: vec![],
            courtyard: [[Nm(0), Nm(0)], [Nm(0), Nm(0)]],
            npth: vec![],
            bodies: vec![],
            show_designator: true,
            ..Default::default()
        };
        p.fp_defs.insert("C_TEST".into(), def);
        p.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "C_TEST".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: [Nm(0), Nm(0)],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), hv)],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        p
    }

    fn rule(name: &str, scope: Scope, kind: RuleKind) -> Rule {
        Rule {
            name: name.into(),
            enabled: true,
            priority: 1,
            scope,
            scope2: Scope::All,
            kind,
        }
    }

    #[test]
    fn a_net_in_two_classes_matches_the_rules_of_both() {
        let mut p = board();
        let hv = p.net_by_name("HV_IN").unwrap();
        let props = p.item_props(BoardItem::Via(0));
        assert_eq!(props.net_classes, vec!["Power".to_string(), "HighVoltage".to_string()]);
        p.rules
            .add(rule("Power clearance", Scope::NetClass("Power".into()), RuleKind::Clearance { min: mm(0.4) }))
            .unwrap();
        p.rules
            .add(rule(
                "HV clearance",
                Scope::NetClass("HighVoltage".into()),
                RuleKind::Clearance { min: mm(0.8) },
            ))
            .unwrap();
        let a = p.item_props(BoardItem::Via(0));
        assert!(Scope::NetClass("Power".into()).matches(&a));
        assert!(Scope::NetClass("HighVoltage".into()).matches(&a));
        assert!(!Scope::NetClass("Other".into()).matches(&a));
        assert!(crate::model::rules::query_matches("InNetClass('HighVoltage')", &a));
        // Both rules match with the same priority and specificity: the earlier rule in the list wins.
        assert_eq!(p.rules.clearance(&a, &a), mm(0.4));
        let hv_rule = p.rules.rules.iter().position(|r| r.name == "HV clearance").unwrap();
        let r = p.rules.rules.remove(hv_rule);
        let power_rule = p.rules.rules.iter().position(|x| x.name == "Power clearance").unwrap();
        p.rules.rules.insert(power_rule, r);
        assert_eq!(p.rules.clearance(&a, &a), mm(0.8));
        // Removing the extra class leaves the net in its primary class only.
        p.remove_net_from_extra_class(hv, "HighVoltage").unwrap();
        let b = p.item_props(BoardItem::Via(0));
        assert!(!Scope::NetClass("HighVoltage".into()).matches(&b));
        assert!(Scope::NetClass("Power".into()).matches(&b));
    }

    #[test]
    fn extra_class_never_duplicates_the_primary_class() {
        let mut p = board();
        let hv = p.net_by_name("HV_IN").unwrap();
        p.add_net_to_extra_class(hv, "Power").unwrap();
        assert!(p.net(hv).unwrap().classes.iter().all(|c| c != "Power"));
        p.add_net_to_extra_class(hv, "HighVoltage").unwrap();
        p.add_net_to_extra_class(hv, "HighVoltage").unwrap();
        assert_eq!(p.net(hv).unwrap().classes, vec!["HighVoltage".to_string()]);
        assert!(p.add_net_to_extra_class(hv, "Nope").is_err());
        p.remove_net_from_extra_class(hv, "HighVoltage").unwrap();
        assert!(p.net(hv).unwrap().classes.is_empty());
        assert_eq!(p.net(hv).unwrap().class, "Power", "the primary class is kept");
    }

    #[test]
    fn a_via_in_a_via_class_matches_via_class() {
        let mut p = board();
        p.add_object_class(ClassKind::Via, "Stitch").unwrap();
        assert!(p.add_object_class(ClassKind::Via, "Stitch").is_err(), "names are unique per kind");
        assert!(p.add_object_class(ClassKind::Net, "X").is_err(), "net classes use their own functions");
        p.add_via_to_class(0, "Stitch").unwrap();
        p.add_via_to_class(0, "Stitch").unwrap();
        assert_eq!(p.vias[0].classes, vec!["Stitch".to_string()], "no duplicates");
        let v = p.item_props(BoardItem::Via(0));
        assert!(Scope::ViaClass("Stitch".into()).matches(&v));
        assert!(!Scope::ViaClass("Other".into()).matches(&v));
        assert!(crate::model::rules::query_matches("InViaClass('Stitch')", &v));
        p.remove_via_from_class(0, "Stitch").unwrap();
        assert!(!Scope::ViaClass("Stitch".into()).matches(&p.item_props(BoardItem::Via(0))));
        assert!(p.add_via_to_class(0, "Missing").is_err());
        assert!(p.add_via_to_class(9, "Stitch").is_err());
    }

    #[test]
    fn a_pad_in_a_pad_class_matches_pad_class() {
        let mut p = board();
        p.add_object_class(ClassKind::Pad, "Shield").unwrap();
        p.add_pad_to_class(0, "1", "Shield").unwrap();
        let pad = p.item_props(BoardItem::Pad { fp: 0, pad: 0 });
        assert_eq!(pad.pad_classes, vec!["Shield".to_string()]);
        assert!(Scope::PadClass("Shield".into()).matches(&pad));
        assert!(crate::model::rules::query_matches("InPadClass('Shield')", &pad));
        p.remove_pad_from_class(0, "1", "Shield").unwrap();
        assert!(p.footprints[0].pad_classes.is_empty(), "an emptied pad drops out of the list");
        assert!(p.add_pad_to_class(0, "1", "Nope").is_err());
    }

    #[test]
    fn a_layer_class_matches_the_layers_it_lists() {
        let mut p = board();
        p.add_object_class(ClassKind::Layer, "Inner").unwrap();
        p.add_layer_to_class(Layer::Mid(1), "Inner").unwrap();
        p.add_layer_to_class(Layer::Mid(1), "Inner").unwrap();
        assert_eq!(p.object_classes[0].layers, vec![Layer::Mid(1)]);
        let props = ObjectProps {
            layer: Some(Layer::Mid(1)),
            layer_classes: p.layer_classes_of(Layer::Mid(1)),
            ..Default::default()
        };
        assert!(Scope::LayerClass("Inner".into()).matches(&props));
        assert!(crate::model::rules::query_matches("InLayerClass('Inner')", &props));
        let top = ObjectProps {
            layer: Some(Layer::Top),
            layer_classes: p.layer_classes_of(Layer::Top),
            ..Default::default()
        };
        assert!(!Scope::LayerClass("Inner".into()).matches(&top));
        p.remove_layer_from_class(Layer::Mid(1), "Inner").unwrap();
        assert!(p.layer_classes_of(Layer::Mid(1)).is_empty());
    }

    #[test]
    fn renaming_and_removing_object_classes_follows_members_and_rules() {
        let mut p = board();
        p.add_object_class(ClassKind::Via, "Stitch").unwrap();
        p.add_object_class(ClassKind::Pad, "Shield").unwrap();
        p.add_pad_to_class(0, "1", "Shield").unwrap();
        p.add_via_to_class(0, "Stitch").unwrap();
        p.rules
            .add(rule("Stitch rule", Scope::ViaClass("Stitch".into()), RuleKind::Clearance { min: mm(0.3) }))
            .unwrap();
        p.rules
            .add(rule("Shield rule", Scope::PadClass("Shield".into()), RuleKind::Clearance { min: mm(0.3) }))
            .unwrap();
        assert!(p.class_problems().is_empty(), "{:?}", p.class_problems());

        p.rename_object_class(ClassKind::Via, "Stitch", "Fence").unwrap();
        p.rename_object_class(ClassKind::Pad, "Shield", "Guard").unwrap();
        assert_eq!(p.vias[0].classes, vec!["Fence".to_string()]);
        assert_eq!(p.footprints[0].pad_classes, vec![("1".to_string(), vec!["Guard".to_string()])]);
        assert_eq!(p.rules.get("Stitch rule").unwrap().scope, Scope::ViaClass("Fence".into()));
        assert_eq!(p.rules.get("Shield rule").unwrap().scope, Scope::PadClass("Guard".into()));
        assert!(p.class_problems().is_empty(), "{:?}", p.class_problems());
        p.add_object_class(ClassKind::Via, "Other").unwrap();
        assert!(p.rename_object_class(ClassKind::Via, "Fence", "Other").is_err(), "names are unique per kind");
        assert!(
            p.rename_object_class(ClassKind::Pad, "Shield", "Guard").is_err(),
            "the pad class is already renamed"
        );

        p.remove_object_class(ClassKind::Via, "Fence").unwrap();
        assert!(p.vias[0].classes.is_empty());
        assert!(p.object_classes.iter().all(|c| c.name != "Fence"));
        assert_eq!(p.class_problems().len(), 1, "the rule scoped to the removed via class is reported");
        assert!(p.remove_object_class(ClassKind::Via, "Fence").is_err());
    }

    #[test]
    fn object_class_scopes_round_trip_through_json() {
        let s = Scope::And(vec![Scope::ViaClass("A".into()), Scope::PadClass("B".into()), Scope::LayerClass("C".into())]);
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Scope>(&text).unwrap(), s);
        assert_eq!(
            crate::model::rules::scope_as_query(&s),
            "InViaClass('A') And InPadClass('B') And InLayerClass('C')"
        );
        assert_eq!(
            serde_json::from_str::<Scope>(r#"{"NetClass":"Power"}"#).unwrap(),
            Scope::NetClass("Power".into())
        );
    }
}
