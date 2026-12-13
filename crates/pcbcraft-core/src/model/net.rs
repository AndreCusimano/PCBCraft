//! Nets and net classes of a board. A net is a named electrical connection; copper objects (tracks,
//! vias and footprint pads) point at one by id. Net names compare case-sensitively (GND is not gnd).
use super::{Footprint, Pcb};
use crate::units::Nm;
use serde::{Deserialize, Serialize};

/// Id of a net on one board. `NetId(0)` means "no net".
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NetId(pub u32);

impl NetId {
    pub const NONE: NetId = NetId(0);

    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Net {
    pub id: NetId,
    pub name: String,
    /// Name of the net class the net belongs to (see `Pcb::net_classes`).
    pub class: String,
    pub color: Option<[u8; 3]>,
    /// More net classes the net belongs to, after `class` (rule scopes only; `class` gives the design values;
    /// format 36).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
}

impl Net {
    /// Every net class of the net: `class` first, then `classes`.
    pub fn all_classes(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.class.as_str()).chain(self.classes.iter().map(String::as_str))
    }

    /// Whether the net is in class `name`.
    pub fn in_class(&self, name: &str) -> bool {
        self.all_classes().any(|c| c == name)
    }
}

/// Design values shared by the nets of one class.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetClass {
    pub name: String,
    pub track_width: Nm,
    pub clearance: Nm,
    pub via_dia: Nm,
    pub via_hole: Nm,
}

impl NetClass {
    pub const DEFAULT: &'static str = "Default";

    pub fn default_class() -> NetClass {
        NetClass {
            name: Self::DEFAULT.into(),
            track_width: Nm::from_mm(0.25),
            clearance: Nm::from_mm(0.2),
            via_dia: Nm::from_mm(0.8),
            via_hole: Nm::from_mm(0.4),
        }
    }
}

/// The class list of a board that has none saved: just "Default".
pub fn default_net_classes() -> Vec<NetClass> {
    vec![NetClass::default_class()]
}

impl super::Project {
    /// The project's net classes with "Default" first; "Default" is added when the project has none saved.
    pub fn net_class_list(&self) -> Vec<NetClass> {
        let mut out = self.net_classes.clone();
        if !out.iter().any(|c| c.name == NetClass::DEFAULT) {
            out.insert(0, NetClass::default_class());
        }
        out.sort_by_key(|c| c.name != NetClass::DEFAULT);
        out
    }
}

/// Used when a board somehow lacks its "Default" class (`ensure_net_classes` prevents that).
static FALLBACK_CLASS: std::sync::OnceLock<NetClass> = std::sync::OnceLock::new();

impl Pcb {
    /// Adds the "Default" class if the board does not have it.
    pub fn ensure_net_classes(&mut self) {
        if !self.net_classes.iter().any(|c| c.name == NetClass::DEFAULT) {
            self.net_classes.insert(0, NetClass::default_class());
        }
    }

    pub fn net(&self, id: NetId) -> Option<&Net> {
        if id.is_none() {
            return None;
        }
        self.nets.iter().find(|n| n.id == id)
    }

    pub fn net_by_name(&self, name: &str) -> Option<NetId> {
        self.nets.iter().find(|n| n.name == name).map(|n| n.id)
    }

    /// Returns the id of the net called `name`, creating it in class `class` if it does not exist.
    /// Ids start at 1 and follow the largest one in use, so removed ids are not handed out again
    /// while a higher one exists.
    pub fn add_net(&mut self, name: &str, class: &str) -> NetId {
        let name = name.trim();
        if let Some(id) = self.net_by_name(name) {
            return id;
        }
        let id = NetId(self.nets.iter().map(|n| n.id.0).max().unwrap_or(0) + 1);
        self.nets.push(Net {
            classes: vec![],
            id,
            name: name.to_string(),
            class: class.to_string(),
            color: None,
        });
        id
    }

    /// Gives net `id` a new name. Names must not be empty or used by another net.
    pub fn rename_net(&mut self, id: NetId, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("A net needs a name".into());
        }
        if self.net_by_name(new).is_some_and(|other| other != id) {
            return Err(format!("A net called {new} already exists"));
        }
        let net = self.nets.iter_mut().find(|n| n.id == id).ok_or("No such net")?;
        net.name = new.to_string();
        Ok(())
    }

    /// Deletes a net and clears it from every track, via and pad that used it.
    pub fn remove_net(&mut self, id: NetId) {
        self.nets.retain(|n| n.id != id);
        for t in &mut self.tracks {
            if t.net == id {
                t.net = NetId::NONE;
            }
        }
        for v in &mut self.vias {
            if v.net == id {
                v.net = NetId::NONE;
            }
        }
        for f in &mut self.footprints {
            f.pad_nets.retain(|(_, n)| *n != id);
        }
    }

    /// The net of pad `pad` (its number) of footprint `fp`; no net when the pad has none.
    pub fn pad_net(&self, fp: &Footprint, pad: &str) -> NetId {
        fp.pad_nets.iter().find(|(p, _)| p == pad).map_or(NetId::NONE, |(_, n)| *n)
    }

    /// Sets the net of pad `pad` of footprint number `fp_index`. `NetId::NONE` removes the entry.
    /// Does nothing if there is no such footprint.
    pub fn set_pad_net(&mut self, fp_index: usize, pad: &str, id: NetId) {
        let Some(f) = self.footprints.get_mut(fp_index) else { return };
        f.pad_nets.retain(|(p, _)| p != pad);
        if !id.is_none() {
            f.pad_nets.push((pad.to_string(), id));
        }
    }

    /// The class of net `id`; nets without a known class, and no net at all, use "Default".
    /// Reads the class values for routing and DRC.
    pub fn net_class_of(&self, id: NetId) -> &NetClass {
        let class = self.net(id).map(|n| n.class.as_str()).unwrap_or(NetClass::DEFAULT);
        self.net_classes
            .iter()
            .find(|c| c.name == class)
            .or_else(|| self.net_classes.iter().find(|c| c.name == NetClass::DEFAULT))
            .unwrap_or_else(|| FALLBACK_CLASS.get_or_init(NetClass::default_class))
    }

    /// How many tracks, vias and pads are on net `id`.
    pub fn objects_on_net(&self, id: NetId) -> (usize, usize, usize) {
        let tracks = self.tracks.iter().filter(|t| t.net == id).count();
        let vias = self.vias.iter().filter(|v| v.net == id).count();
        let pads: usize = self.footprints.iter().map(|f| f.pad_nets.iter().filter(|(_, n)| *n == id).count()).sum();
        (tracks, vias, pads)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, Track, Via};
    use serde_json::json;

    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.ensure_net_classes();
        pcb
    }

    fn add_resistor(pcb: &mut Pcb) {
        pcb.footprints.push(demo_pcb().footprints[6].clone());
    }

    #[test]
    fn add_net_ids_start_at_one_and_names_are_reused() {
        let mut pcb = board();
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        assert_eq!((gnd, vcc), (NetId(1), NetId(2)));
        assert_eq!(pcb.add_net("GND", "Power"), gnd, "an existing name gives its id back");
        assert_eq!(pcb.nets.len(), 2);
        assert_eq!(pcb.net(gnd).unwrap().class, NetClass::DEFAULT, "the class of an existing net is kept");
    }

    #[test]
    fn net_names_are_case_sensitive() {
        let mut pcb = board();
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let lower = pcb.add_net("gnd", NetClass::DEFAULT);
        assert_ne!(gnd, lower);
        assert_eq!(pcb.net_by_name("GND"), Some(gnd));
        assert_eq!(pcb.net_by_name("Gnd"), None);
    }

    #[test]
    fn new_ids_follow_the_largest_one_in_use() {
        let mut pcb = board();
        pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.remove_net(b);
        assert_eq!(pcb.add_net("C", NetClass::DEFAULT), NetId(2));
    }

    #[test]
    fn rename_rules() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        assert!(pcb.rename_net(a, "B").is_err(), "no duplicate names");
        assert!(pcb.rename_net(a, "  ").is_err(), "no empty names");
        assert!(pcb.rename_net(NetId(9), "Z").is_err(), "unknown net");
        assert!(pcb.rename_net(a, "A").is_ok(), "keeping the same name is fine");
        pcb.rename_net(a, " Power ").unwrap();
        assert_eq!(pcb.net(a).unwrap().name, "Power");
        assert_eq!(pcb.net(b).unwrap().name, "B");
    }

    #[test]
    fn remove_net_clears_every_reference() {
        let mut pcb = board();
        add_resistor(&mut pcb);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let vcc = pcb.add_net("VCC", NetClass::DEFAULT);
        pcb.tracks.push(Track {
            locked: false,
            layer: crate::model::Layer::Top,
            width: Nm::from_mm(0.3),
            points: vec![],
            net: gnd,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: crate::model::Layer::Top,
            width: Nm::from_mm(0.3),
            points: vec![],
            net: vcc,
        });
        pcb.vias.push(Via {
            pos: [Nm::ZERO; 2],
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: gnd,
            ..Default::default()
        });
        pcb.set_pad_net(0, "1", gnd);
        pcb.set_pad_net(0, "2", vcc);

        pcb.remove_net(gnd);
        assert!(pcb.net(gnd).is_none());
        assert_eq!(pcb.tracks[0].net, NetId::NONE);
        assert_eq!(pcb.tracks[1].net, vcc);
        assert_eq!(pcb.vias[0].net, NetId::NONE);
        assert_eq!(pcb.pad_net(&pcb.footprints[0], "1"), NetId::NONE);
        assert_eq!(pcb.pad_net(&pcb.footprints[0], "2"), vcc);
        assert_eq!(pcb.objects_on_net(gnd), (0, 0, 0));
    }

    #[test]
    fn pad_nets_are_set_and_cleared() {
        let mut pcb = board();
        add_resistor(&mut pcb);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        assert_eq!(pcb.pad_net(&pcb.footprints[0], "1"), NetId::NONE, "a pad starts with no net");
        pcb.set_pad_net(0, "1", gnd);
        assert_eq!(pcb.pad_net(&pcb.footprints[0], "1"), gnd);
        pcb.set_pad_net(0, "1", NetId::NONE);
        assert_eq!(pcb.pad_net(&pcb.footprints[0], "1"), NetId::NONE);
        assert!(pcb.footprints[0].pad_nets.is_empty(), "clearing removes the entry");
        pcb.set_pad_net(5, "1", gnd);
        assert!(pcb.footprints[0].pad_nets.is_empty(), "no footprint 5: nothing happens");
    }

    #[test]
    fn net_class_falls_back_to_default() {
        let mut pcb = board();
        pcb.net_classes.push(NetClass {
            name: "Power".into(),
            track_width: Nm::from_mm(1.0),
            clearance: Nm::from_mm(0.3),
            via_dia: Nm::from_mm(1.2),
            via_hole: Nm::from_mm(0.6),
        });
        let vcc = pcb.add_net("VCC", "Power");
        let sig = pcb.add_net("SIG", "Missing");
        assert_eq!(pcb.net_class_of(vcc).name, "Power");
        assert_eq!(pcb.net_class_of(sig).name, NetClass::DEFAULT);
        assert_eq!(pcb.net_class_of(NetId::NONE).name, NetClass::DEFAULT);
        assert_eq!(pcb.net_class_of(NetId(42)).name, NetClass::DEFAULT);
    }

    #[test]
    fn net_class_fallback_works_without_any_class() {
        let mut pcb = board();
        pcb.net_classes.clear();
        assert_eq!(pcb.net_class_of(NetId::NONE), &NetClass::default_class());
    }

    #[test]
    fn ensure_net_classes_adds_default_once() {
        let mut pcb = Pcb::default();
        pcb.net_classes.clear();
        pcb.ensure_net_classes();
        pcb.ensure_net_classes();
        assert_eq!(pcb.net_classes, vec![NetClass::default_class()]);
    }

    #[test]
    fn net_id_is_a_plain_number_in_json() {
        assert_eq!(serde_json::to_value(NetId(7)).unwrap(), json!(7));
        let id: NetId = serde_json::from_value(json!(3)).unwrap();
        assert_eq!(id, NetId(3));
    }

    #[test]
    fn default_class_values() {
        let c = NetClass::default_class();
        assert_eq!(c.name, "Default");
        assert_eq!(
            (c.track_width, c.clearance, c.via_dia, c.via_hole),
            (Nm::from_mm(0.25), Nm::from_mm(0.2), Nm::from_mm(0.8), Nm::from_mm(0.4))
        );
    }

    #[test]
    fn objects_on_net_counts_tracks_vias_and_pads() {
        let mut pcb = board();
        add_resistor(&mut pcb);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        pcb.tracks.push(Track {
            locked: false,
            layer: crate::model::Layer::Top,
            width: Nm::from_mm(0.3),
            points: vec![],
            net: gnd,
        });
        pcb.vias.push(Via {
            pos: [Nm::ZERO; 2],
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: gnd,
            ..Default::default()
        });
        pcb.set_pad_net(0, "1", gnd);
        assert_eq!(pcb.objects_on_net(gnd), (1, 1, 1));
    }

    #[test]
    fn a_board_saved_with_nets_round_trips() {
        let mut pcb = demo_pcb();
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        pcb.tracks[0].net = gnd;
        pcb.set_pad_net(6, "1", gnd);
        let json = serde_json::to_string(&pcb).unwrap();
        let back: Pcb = serde_json::from_str(&json).unwrap();
        assert_eq!(back.nets, pcb.nets);
        assert_eq!(back.net_classes, pcb.net_classes);
        assert_eq!(back.tracks[0].net, gnd);
        assert_eq!(back.pad_net(&back.footprints[6], "1"), gnd);
    }

    #[test]
    fn an_old_board_without_nets_loads_with_the_default_class() {
        let mut v = serde_json::to_value(demo_pcb()).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("nets");
        obj.remove("net_classes");
        for t in obj["tracks"].as_array_mut().unwrap() {
            t.as_object_mut().unwrap().remove("net");
        }
        for f in obj["footprints"].as_array_mut().unwrap() {
            f.as_object_mut().unwrap().remove("pad_nets");
        }
        let mut pcb: Pcb = serde_json::from_value(v).unwrap();
        assert!(pcb.nets.is_empty());
        assert_eq!(pcb.tracks[0].net, NetId::NONE);
        assert_eq!(pcb.net_classes, default_net_classes(), "an absent class list loads as Default");
        pcb.ensure_net_classes();
        assert_eq!(pcb.net_classes, default_net_classes());
    }
}
