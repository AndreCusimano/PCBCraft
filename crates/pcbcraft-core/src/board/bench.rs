//! Large generated boards for the spatial index tests: `board::spatial` is checked against brute force
//! on them. Test-only.
#![cfg(any(test, feature = "test-support"))]

use crate::model::*;
use crate::units::{Nm, Pt};

/// Deterministic pseudo-random numbers (no crate needed; the same board every run).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        self.next_u64() as f64 / (1u64 << 31) as f64
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
}

/// Nets of the generated boards.
pub const BENCH_NETS: usize = 300;

/// A board of `fps` footprints, `tracks` horizontal tracks (10 segments each) and `vias` vias on
/// `layers` copper layers, in a 1000 x 1250 mm box.
///
/// Footprints sit on a 12 mm grid in the left block (x < 300 mm). Each track has a lane of its own
/// (0.6 mm pitch, 0.2 mm wide) in the right block, so tracks of one layer keep 0.4 mm apart and
/// nothing shorts. Each via sits on a point of a track, with the track's net. Footprint pads take
/// the nets in turn, so the board has many clusters per net.
pub fn big_board(fps: usize, tracks: usize, vias: usize, layers: usize) -> Pcb {
    let mut pcb = Pcb::default();
    pcb.board_w = Nm::from_mm(1000.0);
    pcb.board_h = Nm::from_mm(1250.0);
    pcb.corner = Nm::ZERO;
    pcb.stackup = Stackup::with_copper_layers(layers);
    let nets: Vec<NetId> = (0..BENCH_NETS).map(|i| pcb.add_net(&format!("N{i}"), "Default")).collect();
    for d in builtin_footprints() {
        pcb.fp_defs.insert(d.name.clone(), d);
    }

    let cols = 25;
    for i in 0..fps {
        let name = FOOTPRINT_NAMES[i % FOOTPRINT_NAMES.len()];
        let pads = pcb.fp_defs[name].pads.clone();
        let pad_nets = pads
            .iter()
            .enumerate()
            .map(|(k, p)| (p.number.clone(), nets[(i * 3 + k) % BENCH_NETS]))
            .collect();
        let (c, r) = (i % cols, i / cols);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: i as u64 + 1,
            footprint: name.into(),
            designator: format!("U{i}"),
            comment: String::new(),
            pos: [Nm::from_mm(10.0 + c as f64 * 12.0), Nm::from_mm(10.0 + r as f64 * 12.0)],
            rot_deg: ((i % 4) * 90) as f32,
            bottom: i % 5 == 0,
            component: String::new(),
            locked: false,
            pad_nets,
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }

    let copper = pcb.stackup.copper_layers();
    let mut rng = Rng::new(0x5eed);
    for t in 0..tracks {
        let y = 5.0 + t as f64 * 0.6;
        let x0 = 320.0 + rng.unit() * 300.0;
        let len = 50.0 + rng.unit() * 250.0;
        let points: Vec<Pt> = (0..=10).map(|k| [Nm::from_mm(x0 + len * k as f64 / 10.0), Nm::from_mm(y)]).collect();
        pcb.tracks.push(Track {
            locked: false,
            layer: copper[t % copper.len()],
            width: Nm::from_mm(0.2),
            points,
            net: nets[t % BENCH_NETS],
        });
    }

    for v in 0..vias.min(tracks * 11) {
        let t = v % tracks;
        let k = (v / tracks) % 11;
        let net = pcb.tracks[t].net;
        let pos = pcb.tracks[t].points[k];
        pcb.vias.push(Via {
            pos,
            dia: Nm::from_mm(0.5),
            hole: Nm::from_mm(0.2),
            net,
            ..Default::default()
        });
    }
    pcb
}
